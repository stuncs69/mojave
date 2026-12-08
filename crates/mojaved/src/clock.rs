use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy)]
struct Accel {
    anchor: Instant,
    base: f64,
    scale: f64,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Clock {
    accel: Option<Accel>,
}

fn real_unix() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

impl Clock {
    pub fn scale(&self) -> f64 {
        self.accel.map_or(1.0, |a| a.scale)
    }

    pub fn now(&self) -> f64 {
        self.at(Instant::now(), real_unix())
    }

    pub fn set_scale(&mut self, scale: f64) {
        self.set_scale_at(scale, Instant::now(), real_unix());
    }

    fn at(&self, instant: Instant, real: f64) -> f64 {
        match self.accel {
            None => real,
            Some(a) => a.base + instant.saturating_duration_since(a.anchor).as_secs_f64() * a.scale,
        }
    }

    fn set_scale_at(&mut self, scale: f64, instant: Instant, real: f64) {
        self.accel =
            if scale == 1.0 { None } else { Some(Accel { anchor: instant, base: self.at(instant, real), scale }) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn accelerates_from_the_moment_it_is_set() {
        let t0 = Instant::now();
        let mut c = Clock::default();
        c.set_scale_at(600.0, t0, 1000.0);
        assert_eq!(c.scale(), 600.0);
        assert!((c.at(t0 + Duration::from_secs(2), 1002.0) - 2200.0).abs() < 1e-6);

        c.set_scale_at(10.0, t0 + Duration::from_secs(2), 1002.0);
        assert!((c.at(t0 + Duration::from_secs(3), 1003.0) - 2210.0).abs() < 1e-6);
    }

    #[test]
    fn scale_one_returns_to_real_time() {
        let t0 = Instant::now();
        let mut c = Clock::default();
        c.set_scale_at(600.0, t0, 1000.0);
        c.set_scale_at(1.0, t0 + Duration::from_secs(5), 1005.0);
        assert_eq!(c.scale(), 1.0);
        assert_eq!(c.at(t0 + Duration::from_secs(6), 1006.0), 1006.0);
    }
}
