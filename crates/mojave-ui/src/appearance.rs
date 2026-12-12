use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::glib;
use mojave_core::config::Config;
use mojave_core::phase::{AppearanceMode, DaySchedule, PhaseState};
use mojave_core::time::LocalTime;
use mojave_theme::Appearance;

use crate::Ctx;

pub const OVERRIDE_TRANSITION: Duration = Duration::from_millis(1400);

pub fn schedule(config: &Config, now: &LocalTime) -> DaySchedule {
    DaySchedule::for_location(config.appearance.location(), now, f64::from(config.appearance.transition_minutes))
}

pub fn target(config: &Config, now: &LocalTime) -> Appearance {
    let s = schedule(config, now);
    match config.appearance.mode {
        AppearanceMode::Adaptive => {
            let m = now.minute_of_day();
            Appearance::resolve(s.state_at(m), s.sun_at(m))
        }
        AppearanceMode::Fixed(p) => Appearance::resolve(PhaseState::fixed(p), s.sun_at(s.representative_minute(p))),
    }
}

pub fn drive(ctx: &Ctx) {
    let c = ctx.clone();
    let last_tick = Rc::new(Cell::new(Instant::now()));
    glib::timeout_add_local(Duration::from_millis(100), move || {
        let fast = c.clock.scale() > 1.0;
        if fast || last_tick.get().elapsed() >= Duration::from_secs(1) {
            last_tick.set(Instant::now());
            let look = target(&c.config.get(), &c.clock.now());
            c.theme.track(look);
        }
        glib::ControlFlow::Continue
    });

    let c = ctx.clone();
    let last_mode = Rc::new(Cell::new(ctx.config.get().appearance.mode));
    let last_loc = Rc::new(Cell::new(ctx.config.get().appearance.location()));
    ctx.config.connect_changed(move |cfg| {
        let a = &cfg.appearance;
        if a.mode != last_mode.get() || a.location() != last_loc.get() {
            last_mode.set(a.mode);
            last_loc.set(a.location());
            c.theme.animate_to(target(cfg, &c.clock.now()), OVERRIDE_TRANSITION);
        }
        c.theme.set_style(a.style);
        c.theme.set_fonts(&a.ui_font, &a.mono_font, a.font_size);
        c.theme.set_background_alpha(a.background_alpha());
    });
}
