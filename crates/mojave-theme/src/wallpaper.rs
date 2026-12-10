use crate::scene::{self, Artwork};
use mojave_core::phase::{Phase, PhaseState, Sun};
pub use mojave_core::wallpaper::SceneId;

pub const COLS: usize = 192;
pub const ROWS: usize = 108;
pub const LEVELS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
pub const PAPER: [u8; 3] = [0x09, 0x09, 0x0b];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Environment {
    pub state: PhaseState,
    pub sun: Sun,
}

impl Environment {
    pub fn new(state: PhaseState, sun: Sun) -> Self {
        Environment { state, sun }
    }

    pub fn fixed(phase: Phase) -> Self {
        let sun = match phase {
            Phase::Dawn => Sun { elevation: 0.12, progress: 0.03 },
            Phase::Daylight => Sun { elevation: 0.95, progress: 0.42 },
            Phase::Dusk => Sun { elevation: 0.15, progress: 0.95 },
            Phase::Night => Sun { elevation: -0.9, progress: 1.5 },
        };
        Environment { state: PhaseState::fixed(phase), sun }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cell {
    pub key: u8,
    pub level: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Cell>,
    pub palette: Vec<[u8; 3]>,
}

impl Frame {
    pub fn cell(&self, col: usize, row: usize) -> Cell {
        self.cells[row * self.cols + col]
    }

    pub fn text(&self) -> String {
        let mut out = String::with_capacity(self.rows * (self.cols * 3 + 1));
        for row in self.cells.chunks(self.cols) {
            out.extend(row.iter().map(|c| LEVELS[usize::from(c.level.min(7))]));
            out.push('\n');
        }
        out
    }
}

pub struct Scene {
    id: SceneId,
    artwork: Box<dyn Artwork>,
    frame: Frame,
}

impl Scene {
    pub fn new(id: SceneId) -> Self {
        Scene {
            id,
            artwork: scene::create(id),
            frame: Frame { cols: COLS, rows: ROWS, cells: vec![Cell::default(); COLS * ROWS], palette: Vec::new() },
        }
    }

    pub fn id(&self) -> SceneId {
        self.id
    }

    pub fn frame(&mut self, env: &Environment, t: f64) -> &Frame {
        let t = if t.is_finite() { t } else { 0.0 };
        self.artwork.render(env, t, &mut self.frame);
        &self.frame
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

pub use crate::scene::halftone::Raster;

pub fn render(id: SceneId, env: &Environment, t: f64, width: u32, height: u32, out: &mut Vec<u8>) {
    let mut scene = Scene::new(id);
    let frame = scene.frame(env, t);
    Raster::new(width, height).draw(frame, out);
}

#[cfg(feature = "png")]
pub fn write_png(
    id: SceneId,
    env: &Environment,
    t: f64,
    width: u32,
    height: u32,
    path: &std::path::Path,
) -> std::io::Result<()> {
    let mut buf = Vec::new();
    render(id, env, t, width.max(1), height.max(1), &mut buf);
    save_png(&buf, width.max(1), height.max(1), path)
}

#[cfg(feature = "png")]
pub fn save_png(rgba: &[u8], width: u32, height: u32, path: &std::path::Path) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU32, Ordering};
    static SEQ: AtomicU32 = AtomicU32::new(0);

    let name = path.file_name().ok_or_else(|| std::io::Error::other("wallpaper path has no file name"))?;
    let tmp = path.with_file_name(format!(
        ".{}.{}-{}.tmp",
        name.to_string_lossy(),
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let write = || -> std::io::Result<()> {
        let file = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        let mut out = std::io::BufWriter::new(file);
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut writer = enc.write_header().map_err(std::io::Error::other)?;
        writer.write_image_data(rgba).map_err(std::io::Error::other)?;
        writer.finish().map_err(std::io::Error::other)?;
        out.flush()?;
        out.into_inner().map_err(std::io::IntoInnerError::into_error)?.sync_all()?;
        std::fs::rename(&tmp, path)
    };
    let result = write();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}
