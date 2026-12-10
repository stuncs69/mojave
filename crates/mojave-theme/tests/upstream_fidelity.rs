use mojave_core::phase::Phase;
use mojave_theme::wallpaper::{COLS, Environment, ROWS, Scene, SceneId};

const TIMES: [(f64, &str); 3] = [(0.0, "0"), (2.5, "2.5"), (11.75, "11.75")];
const KEYS: &str = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";

struct Reference {
    palette: Vec<[u8; 3]>,
    levels: Vec<u8>,
    keys: Vec<u8>,
}

fn reference(slug: &str, t: &str) -> Reference {
    let path = format!("{}/tests/reference/{slug}-{t}.txt", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut lines = text.lines();
    let palette = lines
        .next()
        .unwrap()
        .split(',')
        .map(|h| {
            let v = u32::from_str_radix(h.trim_start_matches('#'), 16).unwrap();
            [(v >> 16) as u8, (v >> 8) as u8, v as u8]
        })
        .collect();
    let mut levels = Vec::new();
    for _ in 0..ROWS {
        levels.extend(lines.next().unwrap().bytes().map(|b| b - b'0'));
    }
    let mut keys = Vec::new();
    for _ in 0..ROWS {
        keys.extend(lines.next().unwrap().bytes().map(|b| KEYS.find(b as char).unwrap() as u8));
    }
    assert_eq!(levels.len(), COLS * ROWS);
    assert_eq!(keys.len(), COLS * ROWS);
    Reference { palette, levels, keys }
}

fn compare(id: SceneId, native: Phase, exact_palette: bool, palette_tolerance: i32, min_rate: f64) {
    for (t, name) in TIMES {
        let want = reference(id.id(), name);
        let mut scene = Scene::new(id);
        let frame = scene.frame(&Environment::fixed(native), t);
        assert_eq!(frame.palette.len(), want.palette.len(), "{} palette size", id.id());
        let mut worst = 0;
        for (a, b) in frame.palette.iter().zip(&want.palette) {
            for c in 0..3 {
                worst = worst.max((i32::from(a[c]) - i32::from(b[c])).abs());
            }
        }
        if exact_palette {
            assert_eq!(frame.palette, want.palette, "{} palette must match exactly", id.id());
        }
        assert!(worst <= palette_tolerance, "{} palette channel off by {worst}", id.id());
        let same = frame
            .cells
            .iter()
            .zip(want.keys.iter().zip(&want.levels))
            .filter(|(c, (k, l))| c.key == **k && c.level == **l)
            .count();
        let same_key = frame.cells.iter().zip(&want.keys).filter(|(c, k)| c.key == **k).count();
        let n = (COLS * ROWS) as f64;
        let rate = same as f64 / n;
        println!(
            "{} t={name}: identical {:.3}% (key {:.3}%, palette max delta {worst})",
            id.id(),
            rate * 100.0,
            same_key as f64 / n * 100.0
        );
        assert!(
            rate >= min_rate,
            "{} t={name}: identical-cell rate {:.3}% below {:.1}%",
            id.id(),
            rate * 100.0,
            min_rate * 100.0
        );
    }
}

#[test]
fn fuji_dawn_lake_matches_upstream() {
    compare(SceneId::FujiDawnLake, Phase::Dawn, true, 0, 0.97);
}

#[test]
fn harbour_neon_skyline_matches_upstream() {
    compare(SceneId::HarbourNeonSkyline, Phase::Night, true, 0, 0.99);
}

#[test]
fn redwood_forest_light_matches_upstream() {
    compare(SceneId::RedwoodForestLight, Phase::Daylight, false, 2, 0.96);
}

#[test]
fn cliff_village_sea_matches_upstream() {
    compare(SceneId::CliffVillageSea, Phase::Daylight, true, 0, 0.94);
}
