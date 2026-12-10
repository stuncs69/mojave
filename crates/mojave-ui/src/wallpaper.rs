use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::cairo::{Format, ImageSurface};
use gtk::glib::{self, SourceId};
use gtk::prelude::*;
use mojave_core::wallpaper::{Scaling, SceneId, WallpaperConfig, WallpaperSource};
use mojave_theme::library::{self, LETTERBOX, Library, Picture};
use mojave_theme::wallpaper::{Environment, Raster, Scene};

use crate::theme::ThemeController;

const MAX_FRAME_GAP: f64 = 1.0;

#[derive(Debug, Clone, PartialEq)]
pub enum ViewSource {
    Scene { id: SceneId, animate: bool, fps: u32 },
    Image { path: PathBuf, scaling: Scaling },
}

impl ViewSource {
    pub fn from_config(w: &WallpaperConfig) -> ViewSource {
        let scene = |id| ViewSource::Scene { id, animate: w.animate, fps: w.fps() };
        match &w.source {
            WallpaperSource::Scene(id) => scene(*id),
            WallpaperSource::Imported(id) => match Library::open_default().get(id) {
                Some(found) => ViewSource::Image { path: found.path, scaling: w.scaling },
                None => scene(SceneId::FujiDawnLake),
            },
            WallpaperSource::File(path) => ViewSource::Image { path: path.clone(), scaling: w.scaling },
        }
    }
}

enum Loaded {
    Loading,
    Ready(Rc<Picture>),
    Failed,
}

struct State {
    source: ViewSource,
    generation: u64,
    scene: Option<Scene>,
    raster: Option<Raster>,
    rgba: Vec<u8>,
    surface: Option<ImageSurface>,
    picture: Loaded,
    composed: Option<((i32, i32), ImageSurface)>,
    t: f64,
    last_tick: Option<Instant>,
    tick: Option<SourceId>,
}

impl State {
    fn reset(&mut self, source: ViewSource) {
        self.source = source;
        self.generation += 1;
        self.scene = None;
        self.raster = None;
        self.surface = None;
        self.composed = None;
        self.picture = Loaded::Loading;
        self.t = 0.0;
        self.last_tick = None;
    }

    fn animation(&self) -> Option<Duration> {
        match &self.source {
            ViewSource::Scene { animate: true, fps, .. } => {
                Some(Duration::from_millis(1000 / u64::from((*fps).max(1))))
            }
            _ => None,
        }
    }

    fn stop(&mut self) {
        if let Some(id) = self.tick.take() {
            id.remove();
        }
        self.last_tick = None;
    }
}

#[derive(Clone)]
pub struct WallpaperView {
    pub widget: gtk::DrawingArea,
    state: Rc<RefCell<State>>,
}

fn sync_animation(state: &Rc<RefCell<State>>, widget: &gtk::DrawingArea) {
    let mut s = state.borrow_mut();
    s.stop();
    let Some(every) = s.animation().filter(|_| widget.is_mapped()) else { return };
    let (weak_state, weak_widget) = (Rc::downgrade(state), widget.downgrade());
    s.tick = Some(glib::timeout_add_local(every, move || {
        let (Some(state), Some(widget)) = (weak_state.upgrade(), weak_widget.upgrade()) else {
            return glib::ControlFlow::Break;
        };
        {
            let mut s = state.borrow_mut();
            let now = Instant::now();
            if let Some(prev) = s.last_tick {
                s.t += now.duration_since(prev).as_secs_f64().min(MAX_FRAME_GAP);
            }
            s.last_tick = Some(now);
        }
        widget.queue_draw();
        glib::ControlFlow::Continue
    }));
}

fn load(state: &Rc<RefCell<State>>, widget: &gtk::DrawingArea) {
    let (generation, path) = {
        let s = state.borrow();
        match &s.source {
            ViewSource::Image { path, .. } => (s.generation, path.clone()),
            ViewSource::Scene { .. } => return,
        }
    };
    let (state, widget) = (state.clone(), widget.downgrade());
    glib::spawn_future_local(async move {
        let shown = path.clone();
        let result = gtk::gio::spawn_blocking(move || library::decode(&path)).await;
        let mut s = state.borrow_mut();
        if s.generation != generation {
            return;
        }
        s.picture = match result {
            Ok(Ok(picture)) => Loaded::Ready(Rc::new(picture)),
            Ok(Err(e)) => {
                eprintln!("wallpaper {}: {e}; showing the default scene", shown.display());
                Loaded::Failed
            }
            Err(_) => Loaded::Failed,
        };
        drop(s);
        if let Some(widget) = widget.upgrade() {
            widget.queue_draw();
        }
    });
}

fn draw_scene<'a>(s: &'a mut State, id: SceneId, env: &Environment, w: i32, h: i32) -> Option<&'a ImageSurface> {
    let t = if s.animation().is_some() { s.t } else { 0.0 };
    let scene = match &mut s.scene {
        Some(scene) if scene.id() == id => scene,
        slot => slot.insert(Scene::new(id)),
    };
    let size = (w as u32, h as u32);
    if s.raster.as_ref().is_none_or(|r| r.size() != size) {
        s.raster = Some(Raster::new(size.0, size.1));
        s.surface = None;
    }
    let frame = scene.frame(env, t);
    let dirty = s.raster.as_mut()?.draw(frame, &mut s.rgba);
    if dirty.is_some() || s.surface.is_none() {
        s.surface = to_surface(&s.rgba, w, h);
    }
    s.surface.as_ref()
}

fn draw_picture(s: &mut State, scaling: Scaling, w: i32, h: i32) -> Option<ImageSurface> {
    let Loaded::Ready(picture) = &s.picture else { return None };
    if let Some((size, surface)) = &s.composed
        && *size == (w, h)
    {
        return Some(surface.clone());
    }
    let mut buf = Vec::new();
    library::compose(picture, scaling, w as u32, h as u32, &mut buf);
    let surface = to_surface(&buf, w, h)?;
    s.composed = Some(((w, h), surface.clone()));
    Some(surface)
}

impl WallpaperView {
    pub fn new(theme: &ThemeController, source: ViewSource) -> Self {
        let widget = gtk::DrawingArea::builder().hexpand(true).vexpand(true).can_target(false).build();
        let state = Rc::new(RefCell::new(State {
            source: source.clone(),
            generation: 0,
            scene: None,
            raster: None,
            rgba: Vec::new(),
            surface: None,
            picture: Loaded::Loading,
            composed: None,
            t: 0.0,
            last_tick: None,
            tick: None,
        }));
        let st = state.clone();
        let th = theme.clone();
        widget.set_draw_func(move |_, cr, w, h| {
            if w <= 0 || h <= 0 {
                return;
            }
            let look = th.appearance();
            let env = Environment::new(look.state, look.sun);
            let mut s = st.borrow_mut();
            let fallback = SceneId::FujiDawnLake;
            let picture = match s.source.clone() {
                ViewSource::Scene { id, .. } => {
                    if let Some(surface) = draw_scene(&mut s, id, &env, w, h) {
                        let _ = cr.set_source_surface(surface, 0.0, 0.0);
                        let _ = cr.paint();
                    }
                    return;
                }
                ViewSource::Image { scaling, .. } => match s.picture {
                    Loaded::Failed => {
                        if let Some(surface) = draw_scene(&mut s, fallback, &env, w, h) {
                            let _ = cr.set_source_surface(surface, 0.0, 0.0);
                            let _ = cr.paint();
                        }
                        return;
                    }
                    _ => draw_picture(&mut s, scaling, w, h),
                },
            };
            match picture {
                Some(surface) => {
                    let _ = cr.set_source_surface(&surface, 0.0, 0.0);
                }
                None => {
                    let [r, g, b] = LETTERBOX.map(|c| f64::from(c) / 255.0);
                    cr.set_source_rgb(r, g, b);
                }
            }
            let _ = cr.paint();
        });
        let weak = widget.downgrade();
        theme.connect_changed(move |_| {
            if let Some(w) = weak.upgrade() {
                w.queue_draw();
            }
        });
        let (st, w) = (state.clone(), widget.clone());
        widget.connect_map(move |_| sync_animation(&st, &w));
        let (st, w) = (state.clone(), widget.clone());
        widget.connect_unmap(move |_| {
            let _ = &w;
            st.borrow_mut().stop();
        });
        load(&state, &widget);
        WallpaperView { widget, state }
    }

    pub fn set_source(&self, source: ViewSource) {
        {
            let mut s = self.state.borrow_mut();
            if s.source == source {
                return;
            }
            s.stop();
            s.reset(source);
        }
        load(&self.state, &self.widget);
        sync_animation(&self.state, &self.widget);
        self.widget.queue_draw();
    }
}

fn to_surface(rgba: &[u8], w: i32, h: i32) -> Option<ImageSurface> {
    let mut surface = ImageSurface::create(Format::Rgb24, w, h).ok()?;
    let stride = surface.stride() as usize;
    {
        let mut data = surface.data().ok()?;
        for y in 0..h as usize {
            let row = &mut data[y * stride..y * stride + w as usize * 4];
            let src = &rgba[y * w as usize * 4..(y + 1) * w as usize * 4];
            for (d, p) in row.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
                let px = (u32::from(p[0]) << 16) | (u32::from(p[1]) << 8) | u32::from(p[2]);
                d.copy_from_slice(&px.to_ne_bytes());
            }
        }
    }
    Some(surface)
}
