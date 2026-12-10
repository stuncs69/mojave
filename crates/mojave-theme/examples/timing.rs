use mojave_core::phase::Phase;
use mojave_theme::wallpaper::{Environment, Raster, Scene, SceneId};
use std::time::Instant;

fn main() {
    let env = Environment::fixed(Phase::Daylight);
    for (w, h) in [(1920, 1080), (1366, 768)] {
        for id in SceneId::ALL {
            let mut scene = Scene::new(id);
            let mut raster = Raster::new(w, h);
            let mut out = Vec::new();
            let start = Instant::now();
            let first = scene.frame(&env, 0.0).clone();
            let build = start.elapsed();
            let start = Instant::now();
            raster.draw(&first, &mut out);
            let full = start.elapsed();
            let (mut frames, mut incremental, mut drawn) = (std::time::Duration::ZERO, std::time::Duration::ZERO, 0u32);
            for step in 1..=60 {
                let start = Instant::now();
                let frame = scene.frame(&env, f64::from(step) / 5.0);
                frames += start.elapsed();
                let start = Instant::now();
                raster.draw(frame, &mut out);
                incremental += start.elapsed();
                drawn += 1;
            }
            println!(
                "{w}x{h} {:<22} first frame {build:>9.2?}  full draw {full:>9.2?}  frame {:>9.2?}  incremental draw {:>9.2?}",
                id.id(),
                frames / drawn,
                incremental / drawn
            );
        }
    }
}
