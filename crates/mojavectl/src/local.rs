use mojave_core::Config;
use mojave_core::phase::{AppearanceMode, DaySchedule, Phase, PhaseState};
use mojave_core::time::LocalTime;
use mojave_theme::Appearance;

pub fn schedule(config: &Config, now: &LocalTime) -> DaySchedule {
    let a = &config.appearance;
    DaySchedule::for_location(a.location(), now, f64::from(a.transition_minutes))
}

pub fn fixed(config: &Config, now: &LocalTime, phase: Phase) -> Appearance {
    let sched = schedule(config, now);
    Appearance::fixed(phase, sched.sun_at(sched.representative_minute(phase)))
}

pub fn at(config: &Config, now: &LocalTime, minute: f64) -> Appearance {
    match config.appearance.mode {
        AppearanceMode::Fixed(p) => fixed(config, now, p),
        AppearanceMode::Adaptive => adaptive_at(config, now, minute),
    }
}

pub fn adaptive_at(config: &Config, now: &LocalTime, minute: f64) -> Appearance {
    let sched = schedule(config, now);
    Appearance::resolve(sched.state_at(minute), sched.sun_at(minute))
}

pub fn pinned_at(config: &Config, now: &LocalTime, phase: Phase, minute: f64) -> Appearance {
    Appearance::resolve(PhaseState::fixed(phase), schedule(config, now).sun_at(minute))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_mode_ignores_the_clock() {
        let mut c = Config::default();
        c.appearance.mode = AppearanceMode::Fixed(Phase::Night);
        let now = LocalTime::default();
        assert_eq!(at(&c, &now, 720.0).state, PhaseState::fixed(Phase::Night));
        c.appearance.mode = AppearanceMode::Adaptive;
        assert_eq!(at(&c, &now, 720.0).state, PhaseState::fixed(Phase::Daylight));
    }
}
