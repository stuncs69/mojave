use std::f64::consts::PI;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::time::LocalTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Dawn,
    Daylight,
    Dusk,
    Night,
}

impl Phase {
    pub const ALL: [Phase; 4] = [Phase::Dawn, Phase::Daylight, Phase::Dusk, Phase::Night];

    pub fn id(self) -> &'static str {
        match self {
            Phase::Dawn => "dawn",
            Phase::Daylight => "daylight",
            Phase::Dusk => "dusk",
            Phase::Night => "night",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Phase::Dawn => "Dawn",
            Phase::Daylight => "Daylight",
            Phase::Dusk => "Dusk",
            Phase::Night => "Night",
        }
    }

    pub fn next(self) -> Phase {
        match self {
            Phase::Dawn => Phase::Daylight,
            Phase::Daylight => Phase::Dusk,
            Phase::Dusk => Phase::Night,
            Phase::Night => Phase::Dawn,
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

impl FromStr for Phase {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "dawn" => Ok(Phase::Dawn),
            "daylight" | "day" => Ok(Phase::Daylight),
            "dusk" => Ok(Phase::Dusk),
            "night" => Ok(Phase::Night),
            other => Err(format!("unknown phase `{other}` (dawn, daylight, dusk, night)")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AppearanceMode {
    #[default]
    Adaptive,
    Fixed(Phase),
}

impl AppearanceMode {
    pub fn id(self) -> &'static str {
        match self {
            AppearanceMode::Adaptive => "adaptive",
            AppearanceMode::Fixed(p) => p.id(),
        }
    }
}

impl fmt::Display for AppearanceMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

impl FromStr for AppearanceMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_ascii_lowercase().as_str() {
            "adaptive" | "auto" => Ok(AppearanceMode::Adaptive),
            other => other
                .parse()
                .map(AppearanceMode::Fixed)
                .map_err(|_| format!("unknown mode `{other}` (adaptive, dawn, daylight, dusk, night)")),
        }
    }
}

impl Serialize for AppearanceMode {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for AppearanceMode {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PhaseState {
    pub from: Phase,
    pub to: Phase,
    pub t: f32,
}

impl PhaseState {
    pub fn fixed(phase: Phase) -> Self {
        Self { from: phase, to: phase, t: 0.0 }
    }

    pub fn dominant(&self) -> Phase {
        if self.t < 0.5 { self.from } else { self.to }
    }

    pub fn is_transitioning(&self) -> bool {
        self.from != self.to && self.t > 0.0 && self.t < 1.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Sun {
    pub elevation: f32,
    pub progress: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DaySchedule {
    pub sunrise: f64,
    pub sunset: f64,
    pub transition: f64,
}

const DEFAULT_SUNRISE: f64 = 6.5 * 60.0;
const DEFAULT_SUNSET: f64 = 18.5 * 60.0;

impl DaySchedule {
    pub fn new(sunrise: f64, sunset: f64, transition: f64) -> Self {
        Self { sunrise, sunset, transition: transition.max(0.0) }
    }

    pub fn for_location(location: Option<(f64, f64)>, date: &LocalTime, transition: f64) -> Self {
        let (rise, set) = location
            .and_then(|(lat, lon)| solar_times(lat, lon, date.day_of_year, date.utc_offset))
            .unwrap_or((DEFAULT_SUNRISE, DEFAULT_SUNSET));
        Self::new(rise, set, transition)
    }

    pub fn boundaries(&self) -> [(Phase, f64); 4] {
        [
            (Phase::Dawn, self.sunrise - 45.0),
            (Phase::Daylight, self.sunrise + 90.0),
            (Phase::Dusk, self.sunset - 75.0),
            (Phase::Night, self.sunset + 45.0),
        ]
    }

    fn half_window(&self) -> f64 {
        let b = self.boundaries();
        let day_gap = (b[2].1 - b[1].1).min(b[1].1 - b[0].1).min(b[3].1 - b[2].1);
        let night_gap = b[0].1 + 1440.0 - b[3].1;
        (self.transition / 2.0).min(day_gap.min(night_gap) / 2.0).max(0.0)
    }

    pub fn state_at(&self, minute: f64) -> PhaseState {
        let m = minute.rem_euclid(1440.0);
        let half = self.half_window();
        let b = self.boundaries();
        for (i, &(phase, centre)) in b.iter().enumerate() {
            let prev = b[(i + 3) % 4].0;

            let d = (m - centre + 720.0).rem_euclid(1440.0) - 720.0;
            if half > 0.0 && d.abs() < half {
                let t = smoothstep((d + half) / (2.0 * half));
                return PhaseState { from: prev, to: phase, t: t as f32 };
            }
        }
        PhaseState::fixed(self.phase_at(m))
    }

    fn phase_at(&self, m: f64) -> Phase {
        let b = self.boundaries();
        if m < b[0].1 || m >= b[3].1 {
            Phase::Night
        } else if m < b[1].1 {
            Phase::Dawn
        } else if m < b[2].1 {
            Phase::Daylight
        } else {
            Phase::Dusk
        }
    }

    pub fn next_change(&self, minute: f64) -> (Phase, f64) {
        let m = minute.rem_euclid(1440.0);
        self.boundaries()
            .iter()
            .map(|&(p, c)| {
                let mut at = c;
                while at <= m {
                    at += 1440.0;
                }
                (p, at)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .expect("four boundaries")
    }

    pub fn sun_at(&self, minute: f64) -> Sun {
        let m = minute.rem_euclid(1440.0);
        let day_len = (self.sunset - self.sunrise).max(1.0);
        let progress = (m - self.sunrise) / day_len;
        let elevation = if (0.0..=1.0).contains(&progress) {
            (progress * PI).sin()
        } else {
            let night_len = 1440.0 - day_len;
            let since_set = (m - self.sunset).rem_euclid(1440.0);
            -(since_set / night_len * PI).sin()
        };
        Sun { elevation: elevation as f32, progress: progress as f32 }
    }

    pub fn representative_minute(&self, phase: Phase) -> f64 {
        match phase {
            Phase::Dawn => self.sunrise + 20.0,
            Phase::Daylight => (self.sunrise + self.sunset) / 2.0 - 60.0,
            Phase::Dusk => self.sunset - 25.0,
            Phase::Night => (self.sunset + 1440.0 + self.sunrise) / 2.0 % 1440.0,
        }
    }
}

fn smoothstep(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

pub fn solar_times(lat: f64, lon: f64, day_of_year: u32, utc_offset_secs: i32) -> Option<(f64, f64)> {
    let g = 2.0 * PI / 365.0 * (f64::from(day_of_year) - 1.0);
    let eqtime = 229.18
        * (0.000075 + 0.001868 * g.cos()
            - 0.032077 * g.sin()
            - 0.014615 * (2.0 * g).cos()
            - 0.040849 * (2.0 * g).sin());
    let decl = 0.006918 - 0.399912 * g.cos() + 0.070257 * g.sin() - 0.006758 * (2.0 * g).cos()
        + 0.000907 * (2.0 * g).sin()
        - 0.002697 * (3.0 * g).cos()
        + 0.00148 * (3.0 * g).sin();
    let lat_r = lat.to_radians();
    let cos_ha = 90.833_f64.to_radians().cos() / (lat_r.cos() * decl.cos()) - lat_r.tan() * decl.tan();
    if !(-1.0..=1.0).contains(&cos_ha) {
        return None;
    }
    let ha = cos_ha.acos().to_degrees();
    let offset = f64::from(utc_offset_secs) / 60.0;
    let rise = 720.0 - 4.0 * (lon + ha) - eqtime + offset;
    let set = 720.0 - 4.0 * (lon - ha) - eqtime + offset;
    Some((rise.rem_euclid(1440.0), set.rem_euclid(1440.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sched() -> DaySchedule {
        DaySchedule::new(DEFAULT_SUNRISE, DEFAULT_SUNSET, 40.0)
    }

    #[test]
    fn stable_phases_through_the_day() {
        let s = sched();
        assert_eq!(s.state_at(3.0 * 60.0), PhaseState::fixed(Phase::Night));
        assert_eq!(s.state_at(7.0 * 60.0), PhaseState::fixed(Phase::Dawn));
        assert_eq!(s.state_at(12.0 * 60.0), PhaseState::fixed(Phase::Daylight));
        assert_eq!(s.state_at(17.8 * 60.0), PhaseState::fixed(Phase::Dusk));
        assert_eq!(s.state_at(23.0 * 60.0), PhaseState::fixed(Phase::Night));
    }

    #[test]
    fn blends_across_boundary() {
        let s = sched();
        let centre = s.boundaries()[2].1;
        let mid = s.state_at(centre);
        assert_eq!((mid.from, mid.to), (Phase::Daylight, Phase::Dusk));
        assert!((mid.t - 0.5).abs() < 1e-6);
        let early = s.state_at(centre - 19.0);
        assert!(early.t < 0.05 && early.from == Phase::Daylight);
        let late = s.state_at(centre + 19.0);
        assert!(late.t > 0.95 && late.to == Phase::Dusk);
    }

    #[test]
    fn next_change_wraps_midnight() {
        let s = sched();
        let (p, at) = s.next_change(23.5 * 60.0);
        assert_eq!(p, Phase::Dawn);
        assert!((at - (1440.0 + DEFAULT_SUNRISE - 45.0)).abs() < 1e-9);
    }

    #[test]
    fn solar_times_mojave_desert_solstice() {
        let (rise, set) = solar_times(34.9, -117.0, 172, -7 * 3600).unwrap();
        assert!((rise - 340.0).abs() < 10.0, "sunrise {rise}");
        assert!((set - 1205.0).abs() < 10.0, "sunset {set}");
    }

    #[test]
    fn polar_night_has_no_sunrise() {
        assert!(solar_times(78.0, 15.0, 355, 3600).is_none());
    }

    #[test]
    fn sun_is_up_only_during_the_day() {
        let s = sched();
        assert!(s.sun_at(12.5 * 60.0).elevation > 0.99);
        assert!(s.sun_at(0.5 * 60.0).elevation < -0.99);
        assert!(s.sun_at(DEFAULT_SUNRISE + 1.0).elevation > 0.0);
    }

    #[test]
    fn mode_round_trips() {
        for m in ["adaptive", "dawn", "daylight", "dusk", "night"] {
            assert_eq!(m.parse::<AppearanceMode>().unwrap().id(), m);
        }
        assert!("noon".parse::<AppearanceMode>().is_err());
    }
}
