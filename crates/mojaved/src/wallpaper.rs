use mojave_core::system::Screen;
use mojave_core::wallpaper::{Scaling, SceneId, WallpaperConfig, WallpaperSource};
use mojave_platform::Damage;
use mojave_theme::library::{self, Picture};
use mojave_theme::wallpaper::{Environment, PAPER, Raster, Rect, Scene};

#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Scene(SceneId),
    Image { id: String, scaling: Scaling },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub content: Content,
    pub animate: bool,
    pub fps: u32,
    pub env: Environment,
    pub screen: Screen,
}

pub fn select(config: &WallpaperConfig, env: &Environment, screen: &Screen) -> Job {
    let content = match &config.source {
        WallpaperSource::Scene(id) => Content::Scene(*id),
        WallpaperSource::Imported(id) => Content::Image { id: id.clone(), scaling: config.scaling },
        WallpaperSource::File(_) => Content::Scene(SceneId::FujiDawnLake),
    };
    Job { content, animate: config.animate, fps: config.fps(), env: *env, screen: screen.clone() }
}

struct Sized {
    size: (u32, u32),
    raster: Raster,
    buf: Vec<u8>,
    dirty: Option<Rect>,
}

pub struct Painter {
    screen: Screen,
    rgba: Vec<u8>,
    scene: Option<Scene>,
    rasters: Vec<Sized>,
}

fn filled(screen: &Screen, colour: [u8; 3]) -> Vec<u8> {
    [colour[0], colour[1], colour[2], 255].repeat(screen.width as usize * screen.height as usize)
}

fn blit(dst: &mut [u8], (dw, dh): (u32, u32), src: &[u8], sw: u32, rect: Rect, at: (i64, i64)) -> Option<Damage> {
    let x0 = (at.0 + i64::from(rect.x)).clamp(0, i64::from(dw));
    let y0 = (at.1 + i64::from(rect.y)).clamp(0, i64::from(dh));
    let x1 = (at.0 + i64::from(rect.x) + i64::from(rect.width)).clamp(0, i64::from(dw));
    let y1 = (at.1 + i64::from(rect.y) + i64::from(rect.height)).clamp(0, i64::from(dh));
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let len = (x1 - x0) as usize * 4;
    for y in y0..y1 {
        let sy = (y - at.1) as usize;
        let sx = (x0 - at.0) as usize;
        let s = (sy * sw as usize + sx) * 4;
        let d = (y as usize * dw as usize + x0 as usize) * 4;
        dst[d..d + len].copy_from_slice(&src[s..s + len]);
    }
    Some(Damage { x: x0 as u32, y: y0 as u32, width: (x1 - x0) as u32, height: (y1 - y0) as u32 })
}

impl Painter {
    pub fn new(screen: &Screen) -> Painter {
        Painter { screen: screen.clone(), rgba: filled(screen, PAPER), scene: None, rasters: Vec::new() }
    }

    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    pub fn pixels(&self) -> &[u8] {
        &self.rgba
    }

    pub fn size(&self) -> (u32, u32) {
        (self.screen.width, self.screen.height)
    }

    pub fn scene(&mut self, id: SceneId, env: &Environment, t: f64) -> Vec<Damage> {
        let mut fresh = false;
        if self.scene.as_ref().map(Scene::id) != Some(id) {
            self.scene = Some(Scene::new(id));
            self.rasters.clear();
            self.rgba = filled(&self.screen, PAPER);
            fresh = true;
        }
        let scene = self.scene.as_mut().expect("scene was just created");
        let frame = scene.frame(env, t);
        for m in &self.screen.monitors {
            let size = (m.geometry.width, m.geometry.height);
            if !self.rasters.iter().any(|s| s.size == size) {
                self.rasters.push(Sized { size, raster: Raster::new(size.0, size.1), buf: Vec::new(), dirty: None });
            }
        }
        for s in &mut self.rasters {
            s.dirty = s.raster.draw(frame, &mut s.buf);
        }
        let mut damage = Vec::new();
        let dims = (self.screen.width, self.screen.height);
        for m in &self.screen.monitors {
            let size = (m.geometry.width, m.geometry.height);
            let Some(s) = self.rasters.iter().find(|s| s.size == size) else { continue };
            let Some(rect) = s.dirty else { continue };
            let at = (i64::from(m.geometry.x), i64::from(m.geometry.y));
            damage.extend(blit(&mut self.rgba, dims, &s.buf, size.0, rect, at));
        }
        if fresh {
            return vec![Damage::full(dims.0, dims.1)];
        }
        damage
    }

    pub fn picture(&mut self, picture: &Picture, scaling: Scaling) -> Vec<Damage> {
        self.scene = None;
        self.rasters.clear();
        self.rgba = filled(&self.screen, library::LETTERBOX);
        let dims = (self.screen.width, self.screen.height);
        let mut composed: Vec<((u32, u32), Vec<u8>)> = Vec::new();
        for m in &self.screen.monitors {
            let size = (m.geometry.width, m.geometry.height);
            let i = match composed.iter().position(|(s, _)| *s == size) {
                Some(i) => i,
                None => {
                    let mut buf = Vec::new();
                    library::compose(picture, scaling, size.0, size.1, &mut buf);
                    composed.push((size, buf));
                    composed.len() - 1
                }
            };
            let whole = Rect { x: 0, y: 0, width: size.0, height: size.1 };
            blit(
                &mut self.rgba,
                dims,
                &composed[i].1,
                size.0,
                whole,
                (i64::from(m.geometry.x), i64::from(m.geometry.y)),
            );
        }
        vec![Damage::full(dims.0, dims.1)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mojave_core::Config;
    use mojave_core::phase::Phase;
    use mojave_core::style::UiStyle;
    use mojave_core::system::{Geometry, Monitor};
    use mojave_core::wallpaper::WallpaperConfig;
    use mojave_theme::wallpaper;

    fn monitor(x: i32, y: i32, width: u32, height: u32) -> Monitor {
        Monitor { name: String::new(), primary: false, geometry: Geometry { x, y, width, height } }
    }

    fn px(buf: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * width + x) * 4) as usize;
        buf[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn each_monitor_gets_its_own_rendering_at_its_origin() {
        let env = Environment::fixed(Phase::Dusk);
        let scene = SceneId::FujiDawnLake;
        let screen =
            Screen { width: 160, height: 90, monitors: vec![monitor(0, 0, 100, 60), monitor(100, 30, 60, 60)] };
        let mut painter = Painter::new(&screen);
        let damage = painter.scene(scene, &env, 0.0);
        assert_eq!(damage, [Damage::full(160, 90)]);

        let mut first = Vec::new();
        wallpaper::render(scene, &env, 0.0, 100, 60, &mut first);
        let mut second = Vec::new();
        wallpaper::render(scene, &env, 0.0, 60, 60, &mut second);
        let img = painter.pixels();
        assert_eq!(px(img, 160, 0, 0), px(&first, 100, 0, 0));
        assert_eq!(px(img, 160, 99, 59), px(&first, 100, 99, 59));
        assert_eq!(px(img, 160, 100, 30), px(&second, 60, 0, 0));
        assert_eq!(px(img, 160, 159, 89), px(&second, 60, 59, 59));
        assert_eq!(px(img, 160, 150, 5), [PAPER[0], PAPER[1], PAPER[2], 255], "no monitor there: paper colour");
    }

    #[test]
    fn monitors_outside_the_screen_are_clipped() {
        let screen =
            Screen { width: 50, height: 40, monitors: vec![monitor(-10, -5, 40, 30), monitor(30, 20, 40, 40)] };
        let mut painter = Painter::new(&screen);
        painter.scene(SceneId::HarbourNeonSkyline, &Environment::fixed(Phase::Night), 0.0);
        assert_eq!(painter.pixels().len(), 50 * 40 * 4);
    }

    #[test]
    fn blits_report_the_clipped_rectangle_in_screen_coordinates() {
        let mut dst = vec![0u8; 20 * 10 * 4];
        let src = vec![7u8; 8 * 8 * 4];
        let rect = Rect { x: 2, y: 1, width: 4, height: 3 };
        assert_eq!(blit(&mut dst, (20, 10), &src, 8, rect, (10, 5)), Some(Damage { x: 12, y: 6, width: 4, height: 3 }));
        assert_eq!(px(&dst, 20, 12, 6), [7; 4]);
        assert_eq!(px(&dst, 20, 11, 6), [0; 4]);
        assert_eq!(blit(&mut dst, (20, 10), &src, 8, rect, (-10, 5)), None, "entirely off the left edge");
        let clipped = blit(&mut dst, (20, 10), &src, 8, Rect { x: 0, y: 0, width: 8, height: 8 }, (16, 6));
        assert_eq!(clipped, Some(Damage { x: 16, y: 6, width: 4, height: 4 }));
    }

    #[test]
    fn pictures_are_composed_per_monitor_without_touching_colours() {
        let picture = Picture { width: 2, height: 1, rgba: vec![255, 0, 0, 255, 0, 0, 255, 255] };
        let screen = Screen { width: 8, height: 2, monitors: vec![monitor(0, 0, 4, 2), monitor(4, 0, 4, 2)] };
        let mut painter = Painter::new(&screen);
        assert_eq!(painter.picture(&picture, Scaling::Stretch), [Damage::full(8, 2)]);
        let img = painter.pixels();
        assert_eq!(px(img, 8, 0, 0), [255, 0, 0, 255]);
        assert_eq!(px(img, 8, 3, 1), [0, 0, 255, 255]);
        assert_eq!(px(img, 8, 4, 0), [255, 0, 0, 255]);
        assert_eq!(px(img, 8, 7, 1), [0, 0, 255, 255]);
    }

    #[test]
    fn the_interface_style_never_reaches_the_wallpaper() {
        let env = Environment::fixed(Phase::Dawn);
        let screen = Screen::single(96, 54);
        let mut jobs = Vec::new();
        let mut renders = Vec::new();
        for style in UiStyle::ALL {
            let mut config = Config::default();
            config.appearance.style = style;
            config.wallpaper =
                WallpaperConfig { source: WallpaperSource::Scene(SceneId::CliffVillageSea), ..config.wallpaper };
            let job = select(&config.wallpaper, &env, &screen);
            let Content::Scene(id) = job.content else { panic!("a scene was configured") };
            let mut buf = Vec::new();
            wallpaper::render(id, &job.env, 12.5, job.screen.width, job.screen.height, &mut buf);
            jobs.push(job);
            renders.push(buf);
        }
        assert!(jobs.windows(2).all(|w| w[0] == w[1]));
        assert!(renders.windows(2).all(|w| w[0] == w[1]));
        assert_eq!(UiStyle::ALL.len(), 4);
    }

    #[test]
    fn imported_sources_select_images_and_unresolved_files_fall_back_to_the_default_scene() {
        let env = Environment::fixed(Phase::Daylight);
        let screen = Screen::single(10, 10);
        let mut config = WallpaperConfig {
            source: WallpaperSource::Imported("0123456789abcdef".into()),
            scaling: Scaling::Tile,
            ..WallpaperConfig::default()
        };
        let job = select(&config, &env, &screen);
        assert_eq!(job.content, Content::Image { id: "0123456789abcdef".into(), scaling: Scaling::Tile });
        config.source = WallpaperSource::File("/old/sea.jpg".into());
        assert_eq!(select(&config, &env, &screen).content, Content::Scene(SceneId::FujiDawnLake));
    }
}
