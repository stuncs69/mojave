use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use mojave_core::ipc::AppearanceInfo;
use mojave_core::paths;
use mojave_core::system::{BatteryState, Screen};
use mojave_core::wallpaper::{SceneId, WallpaperConfig};
use mojave_platform::screenlock;
use mojave_platform::{Platform, RootCanvas};
use mojave_theme::library::{self, Library, Picture};
use mojave_theme::wallpaper::Environment;

use crate::appearance::look_due;
use crate::wallpaper::{self, Content, Painter};

const IDLE_WAIT: Duration = Duration::from_secs(60);
const PAUSE_POLL: Duration = Duration::from_secs(1);
const LOCK_POLL: Duration = Duration::from_secs(1);
const BATTERY_POLL: Duration = Duration::from_secs(15);
const RETRY: Duration = Duration::from_secs(15);
const LOAD_RETRY: Duration = Duration::from_secs(30);
const MAX_FRAME_GAP: f64 = 1.0;

pub struct Plan {
    pub wallpaper: WallpaperConfig,
    pub info: AppearanceInfo,
    pub screen: Screen,
}

pub struct Handle(Sender<Plan>);

impl Handle {
    pub fn send(&self, plan: Plan) {
        let _ = self.0.send(plan);
    }
}

pub fn spawn(platform: Platform) -> Option<Handle> {
    let (tx, rx) = mpsc::channel();
    let spawned =
        std::thread::Builder::new().name("mojaved-wallpaper".into()).spawn(move || Engine::new(platform).run(rx));
    match spawned {
        Ok(_) => Some(Handle(tx)),
        Err(e) => {
            eprintln!("mojaved: cannot start the wallpaper thread: {e}");
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub content: Content,
    pub screen: Screen,
    pub animated: bool,
    pub info: AppearanceInfo,
    pub at: Instant,
    pub frame_at: Instant,
}

pub struct Want<'a> {
    pub content: &'a Content,
    pub screen: &'a Screen,
    pub animate: bool,
    pub paused: bool,
    pub fps: u32,
    pub info: &'a AppearanceInfo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Frame,
    Still,
    Wait(Option<Duration>),
}

pub fn frame_interval(fps: u32) -> Duration {
    Duration::from_micros(1_000_000 / u64::from(fps.max(1)))
}

pub fn decide(shown: Option<&Shown>, want: &Want, now: Instant) -> Step {
    let running = want.animate && !want.paused;
    let Some(shown) = shown.filter(|s| s.content == *want.content && s.screen == *want.screen) else {
        return if running { Step::Frame } else { Step::Still };
    };
    if !matches!(want.content, Content::Scene(_)) {
        return Step::Wait(None);
    }
    if running {
        let due = shown.frame_at + frame_interval(want.fps);
        return if now >= due { Step::Frame } else { Step::Wait(Some(due - now)) };
    }
    let settled = !want.animate && shown.animated;
    if settled || look_due(Some((&shown.info, shown.at)), want.info, now) {
        Step::Still
    } else {
        Step::Wait(want.animate.then_some(PAUSE_POLL))
    }
}

pub fn paused(config: &WallpaperConfig, on_battery: bool, saver: bool) -> bool {
    saver || (config.pause_on_battery && on_battery)
}

struct Loaded {
    id: String,
    picture: Result<Picture, String>,
    at: Instant,
}

#[derive(Default)]
struct Clock {
    t: f64,
    at: Option<Instant>,
}

impl Clock {
    fn advance(&mut self, now: Instant) -> f64 {
        if let Some(prev) = self.at {
            self.t += now.duration_since(prev).as_secs_f64().min(MAX_FRAME_GAP);
        }
        self.at = Some(now);
        self.t
    }
}

struct Engine {
    platform: Platform,
    plan: Option<Plan>,
    canvas: Option<Box<dyn RootCanvas>>,
    painter: Option<Painter>,
    loaded: Option<Loaded>,
    shown: Option<Shown>,
    clock: Clock,
    battery: Option<(Instant, bool)>,
    cache_hash: Option<u64>,
    retry_at: Option<Instant>,
    animation_failed: Option<Screen>,
    last_report: Option<String>,
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3))
}

impl Engine {
    fn new(platform: Platform) -> Engine {
        Engine {
            platform,
            plan: None,
            canvas: None,
            painter: None,
            loaded: None,
            shown: None,
            clock: Clock::default(),
            battery: None,
            cache_hash: None,
            retry_at: None,
            animation_failed: None,
            last_report: None,
        }
    }

    fn run(mut self, rx: Receiver<Plan>) {
        let mut wait = None;
        loop {
            match rx.recv_timeout(wait.unwrap_or(IDLE_WAIT)) {
                Ok(plan) => {
                    self.plan = Some(plan);
                    while let Ok(newer) = rx.try_recv() {
                        self.plan = Some(newer);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            wait = self.step(Instant::now());
        }
    }

    fn report(&mut self, message: String) {
        if self.last_report.as_ref() != Some(&message) {
            eprintln!("mojaved: wallpaper: {message}");
            self.last_report = Some(message);
        }
    }

    fn on_battery(&mut self, now: Instant) -> bool {
        if let Some((at, value)) = self.battery
            && now.duration_since(at) < BATTERY_POLL
        {
            return value;
        }
        let value = self
            .platform
            .power
            .battery()
            .is_some_and(|b| !b.ac_online && matches!(b.state, BatteryState::Discharging | BatteryState::Unknown));
        self.battery = Some((now, value));
        value
    }

    fn resolve(&mut self, content: Content, now: Instant) -> Content {
        let Content::Image { id, .. } = &content else { return content };
        let stale = self
            .loaded
            .as_ref()
            .is_none_or(|l| l.id != *id || (l.picture.is_err() && now.duration_since(l.at) >= LOAD_RETRY));
        if stale {
            let picture = Library::open_default()
                .get(id)
                .ok_or_else(|| "it is not in the wallpaper library".to_owned())
                .and_then(|found| library::decode(&found.path).map_err(|e| format!("{}: {e}", found.path.display())));
            self.loaded = Some(Loaded { id: id.clone(), picture, at: now });
        }
        match self.loaded.as_ref().map(|l| &l.picture) {
            Some(Ok(_)) => content,
            Some(Err(e)) => {
                let message = format!("imported:{id} cannot be shown ({e}); using the default scene");
                self.report(message);
                Content::Scene(SceneId::FujiDawnLake)
            }
            None => content,
        }
    }

    fn step(&mut self, now: Instant) -> Option<Duration> {
        let plan = self.plan.take()?;
        let wait = self.run_plan(&plan, now);
        self.plan = Some(plan);
        wait
    }

    fn run_plan(&mut self, plan: &Plan, now: Instant) -> Option<Duration> {
        if plan.screen.width == 0 || plan.screen.height == 0 || plan.screen.monitors.is_empty() {
            return None;
        }
        if let Some(at) = self.retry_at {
            if now < at {
                return Some(at - now);
            }
            self.retry_at = None;
        }
        let env = Environment::new(plan.info.state, plan.info.sun);
        let job = wallpaper::select(&plan.wallpaper, &env, &plan.screen);
        let content = self.resolve(job.content.clone(), now);
        let animating =
            job.animate && matches!(content, Content::Scene(_)) && self.animation_failed.as_ref() != Some(&plan.screen);
        if screenlock::active() {
            self.clock.at = None;
            return Some(LOCK_POLL);
        }
        let hold = animating && {
            let saver = self.platform.display.screen_saver_active().unwrap_or(false);
            paused(&plan.wallpaper, self.on_battery(now), saver)
        };
        if !animating || hold {
            self.clock.at = None;
        }
        let want = Want {
            content: &content,
            screen: &plan.screen,
            animate: animating,
            paused: hold,
            fps: job.fps,
            info: &plan.info,
        };
        match decide(self.shown.as_ref(), &want, now) {
            Step::Wait(wait) => wait,
            Step::Frame => {
                let t = self.clock.advance(now);
                self.draw(plan, &content, &env, t, true, now)
            }
            Step::Still => {
                let t = if animating { self.clock.t } else { 0.0 };
                self.draw(plan, &content, &env, t, false, now)
            }
        }
    }

    fn draw(
        &mut self,
        plan: &Plan,
        content: &Content,
        env: &Environment,
        t: f64,
        frame: bool,
        now: Instant,
    ) -> Option<Duration> {
        match self.paint(plan, content, env, t) {
            Ok(()) => {
                self.last_report = None;
                let animated = plan.wallpaper.animate && matches!(content, Content::Scene(_));
                let frame_at = if frame { now } else { self.shown.as_ref().map_or(now, |s| s.frame_at) };
                self.shown = Some(Shown {
                    content: content.clone(),
                    screen: plan.screen.clone(),
                    animated,
                    info: plan.info.clone(),
                    at: now,
                    frame_at,
                });
                if frame {
                    return Some(frame_interval(plan.wallpaper.fps()));
                }
                self.write_cache();
                animated.then_some(PAUSE_POLL)
            }
            Err(e) => {
                self.canvas = None;
                self.report(e);
                if frame {
                    self.animation_failed = Some(plan.screen.clone());
                    Some(Duration::ZERO)
                } else {
                    self.retry_at = Some(now + RETRY);
                    Some(RETRY)
                }
            }
        }
    }

    fn paint(&mut self, plan: &Plan, content: &Content, env: &Environment, t: f64) -> Result<(), String> {
        if self.painter.as_ref().is_none_or(|p| p.screen() != &plan.screen) {
            self.painter = Some(Painter::new(&plan.screen));
        }
        let painter = self.painter.as_mut().expect("painter was just created");
        let damage = match content {
            Content::Scene(id) => painter.scene(*id, env, t),
            Content::Image { scaling, .. } => match self.loaded.as_ref().map(|l| &l.picture) {
                Some(Ok(picture)) => painter.picture(picture, *scaling),
                _ => return Err("the wallpaper image is not loaded".into()),
            },
        };
        if self.canvas.is_none() {
            self.canvas = Some(
                self.platform.display.root_canvas().map_err(|e| format!("cannot draw the desktop background: {e}"))?,
            );
        }
        let (width, height) = painter.size();
        let canvas = self.canvas.as_mut().expect("canvas was just opened");
        canvas.present(width, height, painter.pixels(), &damage).map_err(|e| e.to_string())
    }

    fn write_cache(&mut self) {
        let Some(painter) = &self.painter else { return };
        let hash = fnv(painter.pixels());
        if self.cache_hash == Some(hash) {
            return;
        }
        let (width, height) = painter.size();
        let path = paths::cache_dir().join("wallpaper.png");
        let written = std::fs::create_dir_all(paths::cache_dir())
            .and_then(|()| mojave_theme::wallpaper::save_png(painter.pixels(), width, height, &path));
        match written {
            Ok(()) => self.cache_hash = Some(hash),
            Err(e) => self.report(format!("{}: {e}", path.display())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mojave_core::phase::{Phase, PhaseState, Sun};
    use mojave_core::wallpaper::Scaling;

    fn info(from: Phase, t: f32) -> AppearanceInfo {
        AppearanceInfo {
            mode: mojave_core::AppearanceMode::Adaptive,
            state: PhaseState { from, to: Phase::Dusk, t },
            sun: Sun { elevation: 0.2, progress: 0.5 },
            minute: 0.0,
            time_scale: 1.0,
            next: None,
        }
    }

    fn scene() -> Content {
        Content::Scene(SceneId::FujiDawnLake)
    }

    fn shown(content: Content, screen: &Screen, animated: bool, info: &AppearanceInfo, at: Instant) -> Shown {
        Shown { content, screen: screen.clone(), animated, info: info.clone(), at, frame_at: at }
    }

    fn want<'a>(
        content: &'a Content,
        screen: &'a Screen,
        info: &'a AppearanceInfo,
        animate: bool,
        paused: bool,
    ) -> Want<'a> {
        Want { content, screen, animate, paused, fps: 5, info }
    }

    #[test]
    fn animation_runs_at_the_configured_rate() {
        let (t0, screen, i) = (Instant::now(), Screen::single(64, 36), info(Phase::Daylight, 0.1));
        let c = scene();
        let s = shown(c.clone(), &screen, true, &i, t0);
        let w = want(&c, &screen, &i, true, false);
        assert_eq!(decide(None, &w, t0), Step::Frame);
        assert_eq!(decide(Some(&s), &w, t0 + Duration::from_millis(50)), Step::Wait(Some(Duration::from_millis(150))));
        assert_eq!(decide(Some(&s), &w, t0 + Duration::from_millis(200)), Step::Frame);
        assert_eq!(frame_interval(15), Duration::from_micros(66_666));
    }

    #[test]
    fn a_paused_animation_draws_nothing_until_the_phase_moves_on() {
        let (t0, screen, i) = (Instant::now(), Screen::single(64, 36), info(Phase::Daylight, 0.10));
        let c = scene();
        let s = shown(c.clone(), &screen, true, &i, t0);
        let w = want(&c, &screen, &i, true, true);
        let later = t0 + Duration::from_secs(5);
        assert_eq!(decide(Some(&s), &w, later), Step::Wait(Some(PAUSE_POLL)));
        let moved = info(Phase::Daylight, 0.30);
        assert_eq!(
            decide(Some(&s), &want(&c, &screen, &moved, true, true), later),
            Step::Wait(Some(PAUSE_POLL)),
            "throttled"
        );
        assert_eq!(decide(Some(&s), &want(&c, &screen, &moved, true, true), t0 + Duration::from_secs(61)), Step::Still);
        let next_phase = info(Phase::Dusk, 0.0);
        assert_eq!(decide(Some(&s), &want(&c, &screen, &next_phase, true, true), later), Step::Still);
        assert_eq!(decide(Some(&s), &want(&c, &screen, &i, true, false), later), Step::Frame, "resuming draws at once");
    }

    #[test]
    fn a_still_scene_waits_for_real_changes() {
        let (t0, screen, i) = (Instant::now(), Screen::single(64, 36), info(Phase::Daylight, 0.10));
        let c = scene();
        let s = shown(c.clone(), &screen, false, &i, t0);
        let w = want(&c, &screen, &i, false, false);
        let later = t0 + Duration::from_secs(120);
        assert_eq!(decide(Some(&s), &w, later), Step::Wait(None));
        assert_eq!(decide(None, &w, t0), Step::Still);
        let bigger = Screen::single(128, 72);
        assert_eq!(decide(Some(&s), &want(&c, &bigger, &i, false, false), later), Step::Still, "geometry changed");
        let other = Content::Scene(SceneId::CliffVillageSea);
        assert_eq!(decide(Some(&s), &want(&other, &screen, &i, false, false), later), Step::Still, "another scene");
        let was_moving = shown(c.clone(), &screen, true, &i, t0);
        assert_eq!(decide(Some(&was_moving), &w, later), Step::Still, "animation was switched off");
    }

    #[test]
    fn static_images_ignore_the_phase_and_the_clock() {
        let (t0, screen, i) = (Instant::now(), Screen::single(64, 36), info(Phase::Daylight, 0.10));
        let c = Content::Image { id: "0123456789abcdef".into(), scaling: Scaling::Fit };
        let s = shown(c.clone(), &screen, false, &i, t0);
        let night = info(Phase::Night, 0.9);
        let later = t0 + Duration::from_secs(3600);
        assert_eq!(decide(Some(&s), &want(&c, &screen, &night, true, false), later), Step::Wait(None));
        let refit = Content::Image { id: "0123456789abcdef".into(), scaling: Scaling::Tile };
        assert_eq!(decide(Some(&s), &want(&refit, &screen, &i, false, false), later), Step::Still);
    }

    #[test]
    fn pausing_follows_the_battery_and_the_screen_saver() {
        let mut c = WallpaperConfig::default();
        assert!(!paused(&c, false, false));
        assert!(paused(&c, true, false), "pause_on_battery is on by default");
        assert!(paused(&c, false, true));
        c.pause_on_battery = false;
        assert!(!paused(&c, true, false));
    }

    #[test]
    fn the_animation_clock_skips_pauses() {
        let t0 = Instant::now();
        let mut clock = Clock::default();
        assert_eq!(clock.advance(t0), 0.0);
        assert!((clock.advance(t0 + Duration::from_millis(200)) - 0.2).abs() < 1e-9);
        clock.at = None;
        assert!((clock.advance(t0 + Duration::from_secs(3600)) - 0.2).abs() < 1e-9, "a pause adds no time");
        assert!((clock.advance(t0 + Duration::from_secs(3700)) - 1.2).abs() < 1e-9, "a stall adds at most a second");
    }
}
