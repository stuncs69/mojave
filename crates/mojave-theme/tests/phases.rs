use mojave_core::phase::{Phase, PhaseState, Sun};
use mojave_theme::wallpaper::{Environment, Frame, Scene, SceneId};

const INK: [f64; 8] = [0.135, 0.257, 0.378, 0.51, 0.635, 0.757, 0.878, 1.0];

fn brightness(frame: &Frame) -> f64 {
    let lum: Vec<f64> = frame
        .palette
        .iter()
        .map(|c| (0.2126 * f64::from(c[0]) + 0.7152 * f64::from(c[1]) + 0.0722 * f64::from(c[2])) / 255.0)
        .collect();
    let sum: f64 = frame.cells.iter().map(|c| INK[usize::from(c.level)] * lum[usize::from(c.key)]).sum();
    sum / frame.cells.len() as f64
}

fn render(id: SceneId, phase: Phase, t: f64) -> Frame {
    Scene::new(id).frame(&Environment::fixed(phase), t).clone()
}

fn levels(id: SceneId) -> [f64; 4] {
    Phase::ALL.map(|p| brightness(&render(id, p, 3.0)))
}

#[test]
fn daylight_is_brightest_and_night_darkest() {
    for id in [SceneId::FujiDawnLake, SceneId::HarbourNeonSkyline] {
        let [dawn, day, dusk, night] = levels(id);
        println!("{} dawn {dawn:.3} day {day:.3} dusk {dusk:.3} night {night:.3}", id.id());
        assert!(day > dawn && day > dusk, "{}", id.id());
        assert!(dawn > night && dusk > night, "{}", id.id());
    }
}

#[test]
fn phases_are_distinct_and_deterministic() {
    for id in [SceneId::FujiDawnLake, SceneId::HarbourNeonSkyline] {
        let frames = Phase::ALL.map(|p| render(id, p, 5.5));
        for i in 0..4 {
            for j in i + 1..4 {
                let same = frames[i].cells.iter().zip(&frames[j].cells).filter(|(a, b)| a == b).count();
                assert!(same * 10 < frames[i].cells.len() * 7, "{} phases {i} and {j} too similar", id.id());
            }
        }
        let mut warm = Scene::new(id);
        for p in Phase::ALL {
            warm.frame(&Environment::fixed(p), 1.0);
        }
        for p in Phase::ALL {
            assert_eq!(*warm.frame(&Environment::fixed(p), 5.5), frames[p.index()], "{} {}", id.id(), p.id());
        }
    }
}

#[test]
fn transitions_blend_between_phases() {
    for id in [SceneId::FujiDawnLake, SceneId::HarbourNeonSkyline] {
        let sun = Sun { elevation: 0.2, progress: 0.5 };
        let mut previous = None;
        for step in 0..=8 {
            let state = PhaseState { from: Phase::Daylight, to: Phase::Night, t: step as f32 / 8.0 };
            let frame = Scene::new(id).frame(&Environment::new(state, sun), 2.0).clone();
            let b = brightness(&frame);
            if let Some(prev) = previous {
                assert!(b <= prev + 0.03, "{} brightness should fall through the transition", id.id());
            }
            previous = Some(b);
        }
        let end = brightness(&render(id, Phase::Night, 2.0));
        assert!((previous.unwrap() - end).abs() < 1e-9);
    }
}
