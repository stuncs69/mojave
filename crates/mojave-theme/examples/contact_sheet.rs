use mojave_core::phase::Phase;
use mojave_theme::wallpaper::{Environment, PAPER, SceneId, render, save_png, write_png};
use std::path::Path;

const T: f64 = 6.0;
const CELL: (u32, u32) = (480, 270);
const GAP: u32 = 8;

fn main() -> std::io::Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/headless");
    std::fs::create_dir_all(&dir)?;
    let width = CELL.0 * 4 + GAP * 5;
    let height = CELL.1 * 4 + GAP * 5;
    let mut sheet = PAPER.iter().copied().chain([255]).cycle().take((width * height * 4) as usize).collect::<Vec<u8>>();
    let mut tile = Vec::new();
    for (row, id) in SceneId::ALL.into_iter().enumerate() {
        for (col, phase) in Phase::ALL.into_iter().enumerate() {
            render(id, &Environment::fixed(phase), T, CELL.0, CELL.1, &mut tile);
            let x0 = GAP + col as u32 * (CELL.0 + GAP);
            let y0 = GAP + row as u32 * (CELL.1 + GAP);
            for y in 0..CELL.1 {
                let src = (y * CELL.0 * 4) as usize;
                let dst = (((y0 + y) * width + x0) * 4) as usize;
                sheet[dst..dst + (CELL.0 * 4) as usize].copy_from_slice(&tile[src..src + (CELL.0 * 4) as usize]);
            }
        }
        write_png(
            id,
            &Environment::fixed(Phase::Dawn),
            T,
            1920,
            1080,
            &dir.join(format!("wallpaper-{}.png", id.id())),
        )?;
    }
    save_png(&sheet, width, height, &dir.join("wallpaper-contact-sheet.png"))?;
    println!("{}", dir.display());
    Ok(())
}
