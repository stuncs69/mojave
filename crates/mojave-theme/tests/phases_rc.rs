use mojave_core::phase::{Phase, PhaseState, Sun};
use mojave_theme::wallpaper::{COLS, Environment, Frame, ROWS, Scene, SceneId};

const SCENES: [SceneId; 2] = [SceneId::RedwoodForestLight, SceneId::CliffVillageSea];
const KEYS: &str = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";

fn frame(id: SceneId, env: &Environment, t: f64) -> Frame {
    Scene::new(id).frame(env, t).clone()
}

fn fixed(id: SceneId, phase: Phase, t: f64) -> Frame {
    frame(id, &Environment::fixed(phase), t)
}

fn lum(c: [u8; 3]) -> f64 {
    (0.2126 * f64::from(c[0]) + 0.7152 * f64::from(c[1]) + 0.0722 * f64::from(c[2])) / 255.0
}

fn rgb(f: &Frame, x: usize, y: usize) -> [u8; 3] {
    f.palette[usize::from(f.cells[y * COLS + x].key)]
}

fn mean_lum(f: &Frame) -> f64 {
    f.cells.iter().map(|c| lum(f.palette[usize::from(c.key)])).sum::<f64>() / f.cells.len() as f64
}

fn count(f: &Frame, x: std::ops::Range<usize>, y: std::ops::Range<usize>, test: impl Fn([u8; 3]) -> bool) -> usize {
    y.flat_map(|y| x.clone().map(move |x| (x, y))).filter(|&(x, y)| test(rgb(f, x, y))).count()
}

fn changed(a: &Frame, b: &Frame) -> f64 {
    let n = a
        .cells
        .iter()
        .zip(&b.cells)
        .filter(|(p, q)| a.palette[usize::from(p.key)] != b.palette[usize::from(q.key)])
        .count();
    n as f64 / a.cells.len() as f64
}

fn mid(from: Phase, to: Phase, t: f32) -> Environment {
    let sun = Environment::fixed(from).sun;
    Environment::new(PhaseState { from, to, t }, Sun { elevation: sun.elevation, progress: sun.progress })
}

fn reference_rate(id: SceneId, t: &str, secs: f64) -> f64 {
    let path = format!("{}/tests/reference/{}-{t}.txt", env!("CARGO_MANIFEST_DIR"), id.id());
    let text = std::fs::read_to_string(path).unwrap();
    let mut lines = text.lines().skip(1);
    let mut levels = Vec::new();
    for _ in 0..ROWS {
        levels.extend(lines.next().unwrap().bytes().map(|b| b - b'0'));
    }
    let mut keys = Vec::new();
    for _ in 0..ROWS {
        keys.extend(lines.next().unwrap().bytes().map(|b| KEYS.find(b as char).unwrap() as u8));
    }
    let f = fixed(id, Phase::Daylight, secs);
    let same =
        f.cells.iter().zip(keys.iter().zip(&levels)).filter(|(c, (k, l))| c.key == **k && c.level == **l).count();
    same as f64 / (COLS * ROWS) as f64
}

#[test]
fn daylight_is_the_upstream_look() {
    for id in SCENES {
        let rate = reference_rate(id, "0", 0.0);
        assert!(rate >= 0.99, "{} {rate:.4}", id.id());
    }
}

#[test]
fn every_phase_is_a_distinct_valid_picture() {
    for id in SCENES {
        for (i, a) in Phase::ALL.into_iter().enumerate() {
            let fa = fixed(id, a, 6.0);
            assert!(fa.palette.len() <= 62, "{} {a:?}", id.id());
            assert!(fa.cells.iter().all(|c| usize::from(c.key) < fa.palette.len() && c.level < 8));
            for b in Phase::ALL.into_iter().skip(i + 1) {
                let d = changed(&fa, &fixed(id, b, 6.0));
                assert!(d > 0.3, "{} {a:?} vs {b:?}: only {d:.2} of cells differ", id.id());
            }
        }
    }
}

#[test]
fn daylight_is_brightest_and_night_darkest() {
    for id in SCENES {
        let day = mean_lum(&fixed(id, Phase::Daylight, 6.0));
        let dawn = mean_lum(&fixed(id, Phase::Dawn, 6.0));
        let dusk = mean_lum(&fixed(id, Phase::Dusk, 6.0));
        let night = mean_lum(&fixed(id, Phase::Night, 6.0));
        assert!(day > dawn && day > dusk, "{} day {day:.3} dawn {dawn:.3} dusk {dusk:.3}", id.id());
        assert!(dawn > night && dusk > night, "{} dawn {dawn:.3} dusk {dusk:.3} night {night:.3}", id.id());
    }
}

#[test]
fn phases_are_deterministic() {
    for id in SCENES {
        for phase in Phase::ALL {
            let mut warm = Scene::new(id);
            for t in [0.0, 41.3, 7.7] {
                warm.frame(&Environment::fixed(phase), t);
            }
            let a = warm.frame(&Environment::fixed(phase), 3.7).clone();
            assert_eq!(a, fixed(id, phase, 3.7), "{} {phase:?}", id.id());
        }
    }
}

#[test]
fn night_is_calm_without_flicker() {
    for id in SCENES {
        let a = fixed(id, Phase::Night, 6.0);
        let b = fixed(id, Phase::Night, 6.2);
        assert!(changed(&a, &b) < 0.06, "{}", id.id());
    }
}

#[test]
fn transitions_sit_between_their_ends() {
    for id in SCENES {
        for (from, to) in [(Phase::Daylight, Phase::Night), (Phase::Dusk, Phase::Night), (Phase::Night, Phase::Dawn)] {
            let a = fixed(id, from, 6.0);
            let b = fixed(id, to, 6.0);
            let m = frame(id, &mid(from, to, 0.5), 6.0);
            assert!(m.palette.len() <= 62);
            assert!(changed(&m, &a) > 0.05 && changed(&m, &b) > 0.05, "{} {from:?}->{to:?}", id.id());
            let (la, lb, lm) = (mean_lum(&a), mean_lum(&b), mean_lum(&m));
            let (lo, hi) = (la.min(lb), la.max(lb));
            assert!(lm > lo && lm < hi, "{} {from:?}->{to:?}: {la:.3} {lm:.3} {lb:.3}", id.id());
        }
    }
}

#[test]
fn transitions_move_gradually() {
    for id in SCENES {
        let lums: Vec<f64> = [0.0, 0.25, 0.5, 0.75, 1.0]
            .map(|t| mean_lum(&frame(id, &mid(Phase::Daylight, Phase::Night, t), 6.0)))
            .to_vec();
        assert!(lums.windows(2).all(|w| w[0] > w[1]), "{} {lums:?}", id.id());
    }
}

#[test]
fn cliff_night_has_stars_moon_and_lit_windows() {
    let id = SceneId::CliffVillageSea;
    let night = fixed(id, Phase::Night, 6.0);
    let day = fixed(id, Phase::Daylight, 6.0);
    let warm = |c: [u8; 3]| c[0] > 230 && c[1] > 185 && c[2] < 140;
    assert!(count(&night, 96..COLS, 20..90, warm) >= 12);
    assert_eq!(count(&day, 96..COLS, 20..90, warm), 0);
    let bright = |c: [u8; 3]| lum(c) > 0.6;
    assert!(count(&night, 0..96, 0..38, bright) >= 20);
}

#[test]
fn cliff_dusk_is_warm_and_dawn_is_pink() {
    let id = SceneId::CliffVillageSea;
    let glow = |p: Phase| count(&fixed(id, p, 6.0), 0..90, 24..40, |c| i32::from(c[0]) > i32::from(c[2]) + 40);
    assert!(glow(Phase::Dusk) > 90 * 16 / 2);
    assert!(glow(Phase::Dawn) > 90 * 16 / 4);
    assert_eq!(glow(Phase::Daylight), 0);
    assert_eq!(glow(Phase::Night), 0);
}

#[test]
fn redwood_night_has_no_bright_beams_and_a_few_fireflies() {
    let id = SceneId::RedwoodForestLight;
    let night = fixed(id, Phase::Night, 6.0);
    let day = fixed(id, Phase::Daylight, 6.0);
    let air = 190 * 60;
    let bright = |c: [u8; 3]| lum(c) > 0.55;
    assert!(count(&night, 0..COLS, 0..60, bright) * 100 < air);
    assert!(count(&day, 0..COLS, 0..60, bright) * 10 > air);
    let fly = |c: [u8; 3]| c[1] > 200 && c[0] > 150 && c[2] < 120;
    let flies = count(&night, 0..COLS, 30..76, fly);
    assert!((1..=60).contains(&flies), "{flies}");
    assert_eq!(count(&day, 0..COLS, 30..76, fly), 0);
}

#[test]
fn redwood_geometry_is_unchanged_between_phases() {
    let id = SceneId::RedwoodForestLight;
    let dark = |f: &Frame| -> Vec<bool> { (0..COLS).map(|x| lum(rgb(f, x, 20)) < mean_lum(f) * 0.9).collect() };
    let day = dark(&fixed(id, Phase::Daylight, 6.0));
    let dusk = dark(&fixed(id, Phase::Dusk, 6.0));
    let agree = day.iter().zip(&dusk).filter(|(a, b)| a == b).count();
    assert!(agree * 100 >= COLS * 80);
}
