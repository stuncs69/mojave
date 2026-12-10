use mojave_core::phase::Phase;
use mojave_theme::wallpaper::{COLS, Environment, ROWS, Raster, Rect, Scene, SceneId, render};

fn env() -> Environment {
    Environment::fixed(Phase::Dusk)
}

#[test]
fn frames_do_not_depend_on_history() {
    for id in SceneId::ALL {
        let mut busy = Scene::new(id);
        for t in [0.0, 3.3, 91.0, 7.7, 1000.5] {
            busy.frame(&env(), t);
        }
        let after = busy.frame(&env(), 12.25).clone();
        let fresh = Scene::new(id).frame(&env(), 12.25).clone();
        assert_eq!(after, fresh, "{}", id.id());
        assert_eq!(after.cells.len(), COLS * ROWS);
        assert!(!after.palette.is_empty() && after.palette.len() <= 62);
        assert!(after.cells.iter().all(|c| usize::from(c.key) < after.palette.len() && c.level < 8));
    }
}

#[test]
fn raster_bytes_are_reproducible_and_opaque() {
    for id in SceneId::ALL {
        let (mut a, mut b) = (Vec::new(), Vec::new());
        let mut warm = Raster::new(333, 200);
        let mut scratch = Vec::new();
        let mut scene = Scene::new(id);
        for t in [1.0, 2.0] {
            warm.draw(scene.frame(&env(), t), &mut scratch);
        }
        render(id, &env(), 4.5, 333, 200, &mut a);
        let mut again = Scene::new(id);
        again.frame(&env(), 9.0);
        render(id, &env(), 4.5, 333, 200, &mut b);
        assert_eq!(a, b);
        assert_eq!(a.len(), 333 * 200 * 4);
        assert!(a.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
        assert!(a.as_chunks::<4>().0.iter().any(|p| p[..3] != [0x09, 0x09, 0x0b]));
    }
}

fn outside_unchanged(before: &[u8], after: &[u8], width: u32, rect: Option<Rect>) -> bool {
    let w = width as usize;
    before.as_chunks::<4>().0.iter().zip(after.as_chunks::<4>().0).enumerate().all(|(i, (p, q))| {
        let (x, y) = ((i % w) as u32, (i / w) as u32);
        let inside = rect.is_some_and(|r| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height);
        inside || p == q
    })
}

#[test]
fn incremental_draw_equals_full_draw() {
    for id in SceneId::ALL {
        for (width, height) in [(640, 360), (501, 333), (320, 600)] {
            let mut scene = Scene::new(id);
            let mut raster = Raster::new(width, height);
            let mut out = Vec::new();
            for step in 0..8 {
                let t = f64::from(step) * 0.2 + if step > 5 { 30.0 } else { 0.0 };
                let before = out.clone();
                let rect = raster.draw(scene.frame(&env(), t), &mut out);
                let mut full = Vec::new();
                Raster::new(width, height).draw(scene.frame(&env(), t), &mut full);
                assert_eq!(out, full, "{} {width}x{height} step {step}", id.id());
                if step > 0 {
                    assert!(outside_unchanged(&before, &out, width, rect), "{} step {step}", id.id());
                    if rect.is_none() {
                        assert_eq!(before, out);
                    }
                }
            }
        }
    }
}

#[test]
fn identical_frame_reports_no_change() {
    let mut scene = Scene::new(SceneId::FujiDawnLake);
    let mut raster = Raster::new(400, 225);
    let mut out = Vec::new();
    let frame = scene.frame(&env(), 1.0).clone();
    assert!(raster.draw(&frame, &mut out).is_some());
    assert_eq!(raster.draw(&frame, &mut out), None);
}

#[test]
fn changed_stretch_redraws_everything_consistently() {
    let mut scene = Scene::new(SceneId::HarbourNeonSkyline);
    let mut raster = Raster::new(480, 270);
    let mut out = Vec::new();
    let mut frame = scene.frame(&env(), 0.0).clone();
    raster.draw(&frame, &mut out);
    for cell in frame.cells.iter_mut().filter(|c| c.level == 7) {
        cell.level = 3;
    }
    raster.draw(&frame, &mut out);
    let mut full = Vec::new();
    Raster::new(480, 270).draw(&frame, &mut full);
    assert_eq!(out, full);
}

fn quiet_cells(id: SceneId) -> [(usize, usize); 4] {
    match id {
        SceneId::FujiDawnLake => [(185, 40), (175, 32), (182, 26), (170, 38)],
        SceneId::HarbourNeonSkyline => [(5, 2), (100, 5), (180, 3), (40, 8)],
        SceneId::RedwoodForestLight => [(150, 102), (180, 104), (140, 98), (170, 106)],
        SceneId::CliffVillageSea => [(10, 0), (100, 1), (180, 0), (60, 1)],
    }
}

#[test]
fn static_regions_never_change_between_frames() {
    for id in SceneId::ALL {
        for phase in mojave_core::phase::Phase::ALL {
            let environment = Environment::fixed(phase);
            let mut scene = Scene::new(id);
            let first = scene.frame(&environment, 0.0).clone();
            for step in 1..60 {
                let frame = scene.frame(&environment, f64::from(step) * 1.7);
                assert_eq!(frame.palette, first.palette);
                for (col, row) in quiet_cells(id) {
                    assert_eq!(
                        frame.cell(col, row),
                        first.cell(col, row),
                        "{} {} {col},{row} step {step}",
                        id.id(),
                        phase.id()
                    );
                }
            }
        }
    }
}
