use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk::cairo::{Format, ImageSurface};
use gtk::prelude::*;
use gtk::{gio, glib};
use mojave_core::UiStyle;
use mojave_core::config::Config;
use mojave_core::wallpaper::{MAX_FPS, MIN_FPS, Scaling, SceneId, WallpaperSource};
use mojave_theme::library::{self, Imported, Library};
use mojave_theme::wallpaper::{self as renderer, Environment};
use mojave_ui::Ctx;
use mojave_ui::widgets::{self, Segmented};

use crate::appearance::rounded;
use crate::form::{self, group, row};

const THUMB_W: i32 = 140;
const THUMB_H: i32 = 79;
const THUMB_PX: (i32, i32) = (320, 180);
const PREVIEW_W: i32 = 400;
const PREVIEW_H: i32 = 225;
const PREVIEW_PX: (i32, i32) = (960, 540);
const ASPECT: f64 = 16.0 / 9.0;
const HINT: &str = "↑ ↓ ← → choose · enter apply · delete removes the selected image";

pub fn select_scene(cfg: &mut Config, id: SceneId) {
    cfg.wallpaper.source = WallpaperSource::Scene(id);
}

pub fn select_imported(cfg: &mut Config, id: &str) {
    cfg.wallpaper.source = WallpaperSource::Imported(id.to_owned());
}

pub fn remove_imported(cfg: &mut Config, id: &str) {
    if matches!(&cfg.wallpaper.source, WallpaperSource::Imported(current) if current == id) {
        cfg.wallpaper.source = WallpaperSource::default();
    }
}

pub fn set_fps(cfg: &mut Config, fps: f64) {
    cfg.wallpaper.fps = fps.round().clamp(f64::from(MIN_FPS), f64::from(MAX_FPS)) as u32;
}

pub(crate) fn surface(rgba: &[u8], w: i32, h: i32) -> Option<ImageSurface> {
    if w <= 0 || h <= 0 || rgba.len() < w as usize * h as usize * 4 {
        return None;
    }
    let mut surface = ImageSurface::create(Format::Rgb24, w, h).ok()?;
    let stride = surface.stride() as usize;
    {
        let mut data = surface.data().ok()?;
        for (y, src) in rgba.chunks_exact(w as usize * 4).take(h as usize).enumerate() {
            let row = &mut data[y * stride..y * stride + w as usize * 4];
            for (d, p) in row.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<4>().0) {
                let px = (u32::from(p[0]) << 16) | (u32::from(p[1]) << 8) | u32::from(p[2]);
                d.copy_from_slice(&px.to_ne_bytes());
            }
        }
    }
    Some(surface)
}

fn spawn<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(Option<T>) + 'static) {
    glib::spawn_future_local(async move { done(gio::spawn_blocking(job).await.ok()) });
}

#[derive(Clone)]
struct Canvas {
    area: gtk::DrawingArea,
    surface: Rc<RefCell<Option<ImageSurface>>>,
}

impl Canvas {
    fn new(w: i32, h: i32) -> Self {
        let area = gtk::DrawingArea::builder().content_width(w).content_height(h).halign(gtk::Align::Center).build();
        let surface: Rc<RefCell<Option<ImageSurface>>> = Rc::default();
        let held = surface.clone();
        area.set_draw_func(move |_, cr, aw, ah| {
            let (aw, ah) = (f64::from(aw), f64::from(ah));
            let fw = aw.min(ah * ASPECT);
            let fh = fw / ASPECT;
            let (x, y) = ((aw - fw) / 2.0, (ah - fh) / 2.0);
            let radius = match widgets::current_style() {
                UiStyle::Modern => 3.0,
                UiStyle::Soft => 8.0,
                UiStyle::Classic | UiStyle::Console => 0.0,
            };
            rounded(cr, x, y, fw, fh, radius);
            let _ = cr.save();
            cr.clip();
            match held.borrow().as_ref() {
                Some(s) => {
                    cr.translate(x, y);
                    let k = fw / f64::from(s.width());
                    cr.scale(k, k);
                    let _ = cr.set_source_surface(s, 0.0, 0.0);
                }
                None => {
                    let [r, g, b] = renderer::PAPER;
                    cr.set_source_rgb(f64::from(r) / 255.0, f64::from(g) / 255.0, f64::from(b) / 255.0);
                }
            }
            let _ = cr.paint();
            let _ = cr.restore();
        });
        Self { area, surface }
    }

    fn set(&self, rgba: &[u8], (w, h): (i32, i32)) {
        *self.surface.borrow_mut() = surface(rgba, w, h);
        self.area.queue_draw();
    }
}

type EnvKey = (usize, usize, i32, i32);

fn env_key(env: &Environment) -> EnvKey {
    (env.state.from.index(), env.state.to.index(), (env.state.t * 24.0) as i32, (env.sun.elevation * 24.0) as i32)
}

type PreviewKey = (WallpaperSource, Scaling, Option<EnvKey>);

fn render_scenes(env: Environment) -> Vec<Vec<u8>> {
    SceneId::ALL
        .iter()
        .map(|id| {
            let mut out = Vec::new();
            renderer::render(*id, &env, 0.0, THUMB_PX.0 as u32, THUMB_PX.1 as u32, &mut out);
            out
        })
        .collect()
}

fn preview_image(path: &Path, scaling: Scaling) -> Result<Vec<u8>, String> {
    let picture = library::decode(path).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    library::compose(&picture, scaling, PREVIEW_PX.0 as u32, PREVIEW_PX.1 as u32, &mut out);
    Ok(out)
}

fn render_preview(source: WallpaperSource, scaling: Scaling, env: Environment) -> Result<Vec<u8>, String> {
    let scene = |id: SceneId| {
        let mut out = Vec::new();
        renderer::render(id, &env, 0.0, PREVIEW_PX.0 as u32, PREVIEW_PX.1 as u32, &mut out);
        Ok(out)
    };
    match source {
        WallpaperSource::Scene(id) => scene(id),
        WallpaperSource::Imported(id) => match Library::open_default().get(&id) {
            Some(found) => preview_image(&found.path, scaling),
            None => scene(SceneId::FujiDawnLake),
        },
        WallpaperSource::File(path) => preview_image(&path, scaling),
    }
}

fn load_library() -> Vec<(Imported, Option<Vec<u8>>)> {
    let (w, h) = (THUMB_PX.0 as u32, THUMB_PX.1 as u32);
    Library::open_default()
        .list()
        .into_iter()
        .map(|item| {
            let thumb = library::thumbnail(&item.path, w, h).ok().map(|picture| {
                let mut out = Vec::new();
                library::compose(&picture, Scaling::Fill, w, h, &mut out);
                out
            });
            (item, thumb)
        })
        .collect()
}

fn flow(label: &str) -> gtk::FlowBox {
    let flow = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::Single)
        .activate_on_single_click(true)
        .homogeneous(true)
        .min_children_per_line(2)
        .max_children_per_line(4)
        .column_spacing(8)
        .row_spacing(8)
        .valign(gtk::Align::Start)
        .css_classes(["mj-mode-grid"])
        .build();
    flow.update_property(&[gtk::accessible::Property::Label(label)]);
    flow
}

fn card(title: &str, detail: &str, tooltip: &str) -> (gtk::FlowBoxChild, Canvas) {
    let b = widgets::vbox(5);
    b.add_css_class("mj-mode-card");
    let canvas = Canvas::new(THUMB_W, THUMB_H);
    b.append(&canvas.area);
    let name = widgets::label(title, &["mj-heading"]);
    name.set_wrap(true);
    name.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    name.set_max_width_chars(18);
    b.append(&name);
    if !detail.is_empty() {
        let d = widgets::caption(detail);
        d.add_css_class("mj-num");
        d.set_max_width_chars(18);
        b.append(&d);
    }
    let child = gtk::FlowBoxChild::new();
    child.set_child(Some(&b));
    child.set_tooltip_text(Some(tooltip));
    child.update_property(&[gtk::accessible::Property::Label(title), gtk::accessible::Property::Description(tooltip)]);
    (child, canvas)
}

fn children(b: &gtk::Box) -> Vec<gtk::Widget> {
    let mut out = Vec::new();
    let mut next = b.first_child();
    while let Some(w) = next {
        next = w.next_sibling();
        out.push(w);
    }
    out
}

struct View {
    ctx: Ctx,
    scenes: gtk::FlowBox,
    scene_canvases: Vec<Canvas>,
    library: gtk::FlowBox,
    items: RefCell<Vec<Imported>>,
    loaded: Cell<bool>,
    empty: gtk::Label,
    import: gtk::Button,
    remove: gtk::Button,
    error: gtk::Label,
    preview: Canvas,
    caption: gtk::Label,
    guard: Cell<bool>,
    scene_key: Cell<Option<EnvKey>>,
    scene_token: Cell<u64>,
    preview_key: RefCell<Option<PreviewKey>>,
    preview_token: Cell<u64>,
    preview_failed: Cell<bool>,
}

impl View {
    fn environment(&self) -> Environment {
        let look = self.ctx.theme.appearance();
        Environment::new(look.state, look.sun)
    }

    fn refresh(self: &Rc<Self>) {
        self.refresh_scenes();
        self.refresh_preview();
        self.sync();
    }

    fn refresh_scenes(self: &Rc<Self>) {
        let env = self.environment();
        let key = env_key(&env);
        if self.scene_key.replace(Some(key)) == Some(key) {
            return;
        }
        let token = self.scene_token.get() + 1;
        self.scene_token.set(token);
        let this = self.clone();
        spawn(
            move || render_scenes(env),
            move |done| {
                let Some(frames) = done.filter(|_| this.scene_token.get() == token) else { return };
                for (canvas, rgba) in this.scene_canvases.iter().zip(&frames) {
                    canvas.set(rgba, THUMB_PX);
                }
            },
        );
    }

    fn refresh_preview(self: &Rc<Self>) {
        let (source, scaling) = {
            let cfg = self.ctx.config.get();
            (cfg.wallpaper.source.clone(), cfg.wallpaper.scaling)
        };
        let env = self.environment();
        let key = match &source {
            WallpaperSource::Scene(_) => (source.clone(), Scaling::Fill, Some(env_key(&env))),
            _ => (source.clone(), scaling, None),
        };
        if self.preview_key.borrow().as_ref() == Some(&key) {
            return;
        }
        *self.preview_key.borrow_mut() = Some(key);
        let token = self.preview_token.get() + 1;
        self.preview_token.set(token);
        let this = self.clone();
        spawn(
            move || render_preview(source, scaling, env),
            move |done| {
                if this.preview_token.get() != token {
                    return;
                }
                match done {
                    Some(Ok(rgba)) => {
                        this.preview.set(&rgba, PREVIEW_PX);
                        if this.preview_failed.replace(false) {
                            this.show_error("");
                        }
                    }
                    Some(Err(e)) => this.show_error_tagged(&format!("Can't show this image: {e}.")),
                    None => this.show_error_tagged("Can't show this image."),
                }
            },
        );
    }

    fn show_error(&self, text: &str) {
        self.error.set_text(text);
        self.error.set_visible(!text.is_empty());
    }

    fn show_error_tagged(&self, text: &str) {
        self.show_error(text);
        self.preview_failed.set(true);
    }

    fn describe(&self, cfg: &Config) -> String {
        match &cfg.wallpaper.source {
            WallpaperSource::Scene(id) => format!("{} — {}", id.label(), id.description()),
            WallpaperSource::Imported(id) => match self.items.borrow().iter().find(|i| &i.id == id) {
                Some(i) => format!("{} · {}×{}", i.name, i.width, i.height),
                None if self.loaded.get() => format!(
                    "This image is no longer in the library; showing {} instead.",
                    SceneId::FujiDawnLake.label()
                ),
                None => "Imported image".to_owned(),
            },
            WallpaperSource::File(path) => {
                path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
            }
        }
    }

    fn sync(&self) {
        let cfg = self.ctx.config.get();
        self.caption.set_text(&self.describe(&cfg));
        let selected = match &cfg.wallpaper.source {
            WallpaperSource::Imported(id) => self.items.borrow().iter().position(|i| &i.id == id),
            _ => None,
        };
        self.remove.set_sensitive(selected.is_some());
        self.guard.set(true);
        match &cfg.wallpaper.source {
            WallpaperSource::Scene(id) => {
                let index = SceneId::ALL.iter().position(|s| s == id).unwrap_or(0) as i32;
                if let Some(child) = self.scenes.child_at_index(index) {
                    self.scenes.select_child(&child);
                }
                self.library.unselect_all();
            }
            _ => {
                self.scenes.unselect_all();
                match selected.and_then(|i| self.library.child_at_index(i as i32)) {
                    Some(child) => self.library.select_child(&child),
                    None => self.library.unselect_all(),
                }
            }
        }
        self.guard.set(false);
    }

    fn reload_library(self: &Rc<Self>) {
        let this = self.clone();
        spawn(load_library, move |done| {
            let Some(found) = done else {
                this.show_error("The image library could not be read.");
                return;
            };
            this.guard.set(true);
            this.library.remove_all();
            this.guard.set(false);
            let mut items = Vec::with_capacity(found.len());
            for (item, thumb) in found {
                let detail = format!("{}×{} · {:?}", item.width, item.height, item.format);
                let (child, canvas) = card(&item.name, &detail, &item.name);
                if let Some(rgba) = thumb {
                    canvas.set(&rgba, THUMB_PX);
                }
                this.library.append(&child);
                items.push(item);
            }
            this.empty.set_visible(items.is_empty());
            this.library.set_visible(!items.is_empty());
            *this.items.borrow_mut() = items;
            this.loaded.set(true);
            this.sync();
        });
    }

    fn choose_image(self: &Rc<Self>) {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Images (PNG, JPEG, WebP)"));
        for mime in ["image/png", "image/jpeg", "image/webp"] {
            filter.add_mime_type(mime);
        }
        for pattern in ["*.png", "*.jpg", "*.jpeg", "*.webp"] {
            filter.add_suffix(&pattern[2..]);
        }
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder()
            .title("Import wallpaper image")
            .accept_label("Import")
            .modal(true)
            .filters(&filters)
            .default_filter(&filter)
            .build();
        let parent = self.preview.area.root().and_then(|r| r.downcast::<gtk::Window>().ok());
        let this = self.clone();
        dialog.open(parent.as_ref(), gio::Cancellable::NONE, move |picked| {
            let Ok(file) = picked else { return };
            match file.path() {
                Some(path) => this.import_file(path),
                None => this.show_error("Only files on this computer can be imported."),
            }
        });
    }

    fn import_file(self: &Rc<Self>, path: PathBuf) {
        let name = path.file_name().map_or_else(|| "the file".to_owned(), |n| n.to_string_lossy().into_owned());
        self.show_error("");
        self.import.set_sensitive(false);
        let this = self.clone();
        spawn(
            move || Library::open_default().import(&path).map_err(|e| e.to_string()),
            move |done| {
                this.import.set_sensitive(true);
                match done {
                    Some(Ok(item)) => {
                        this.ctx.config.update(|cfg| select_imported(cfg, &item.id));
                        this.reload_library();
                    }
                    Some(Err(e)) => this.show_error(&format!("Couldn't import {name}: {e}.")),
                    None => this.show_error(&format!("Couldn't import {name}: the file could not be read.")),
                }
            },
        );
    }

    fn remove_selected(self: &Rc<Self>) {
        let WallpaperSource::Imported(id) = self.ctx.config.get().wallpaper.source.clone() else { return };
        self.show_error("");
        let this = self.clone();
        let target = id.clone();
        spawn(
            move || Library::open_default().remove(&target).map_err(|e| e.to_string()),
            move |done| match done {
                Some(Ok(())) => {
                    this.ctx.config.update(|cfg| remove_imported(cfg, &id));
                    this.reload_library();
                }
                Some(Err(e)) => this.show_error(&format!("Couldn't remove the image: {e}.")),
                None => this.show_error("Couldn't remove the image."),
            },
        );
    }
}

pub fn build(ctx: &Ctx, col: &gtk::Box) {
    let preview = Canvas::new(PREVIEW_W, PREVIEW_H);
    let caption = widgets::caption("");
    caption.set_halign(gtk::Align::Center);
    caption.set_justify(gtk::Justification::Center);
    caption.set_xalign(0.5);
    let shell = widgets::vbox(8);
    shell.add_css_class("mj-card");
    shell.set_margin_bottom(2);
    for w in [preview.area.upcast_ref::<gtk::Widget>(), caption.upcast_ref()] {
        w.set_margin_start(10);
        w.set_margin_end(10);
    }
    preview.area.set_margin_top(10);
    caption.set_margin_bottom(10);
    preview.area.update_property(&[gtk::accessible::Property::Label("Wallpaper preview")]);
    shell.append(&preview.area);
    shell.append(&caption);
    col.append(&widgets::section("Preview"));
    col.append(&shell);

    let scenes = flow("Adaptive wallpapers");
    let mut scene_canvases = Vec::with_capacity(SceneId::ALL.len());
    for id in SceneId::ALL {
        let (child, canvas) = card(id.label(), "", id.description());
        scenes.append(&child);
        scene_canvases.push(canvas);
    }
    col.append(&widgets::section("Adaptive wallpapers"));
    col.append(&scenes);
    let note = widgets::caption("Drawn live and follow the time of day. Interface style never changes them.");
    note.set_margin_top(6);
    col.append(&note);

    let library = flow("Imported images");
    let empty =
        widgets::caption("No imported images yet. Import a PNG, JPEG or WebP file to use it as your wallpaper.");
    let import = widgets::button(None, "Import image…");
    let remove = widgets::button(None, "Remove");
    remove.set_tooltip_text(Some("Remove the selected imported image from the library"));
    remove.set_sensitive(false);
    let bar = widgets::hbox(6);
    let title = widgets::section("Imported images");
    title.set_hexpand(true);
    bar.append(&title);
    bar.append(&import);
    bar.append(&remove);
    col.append(&bar);
    let error = widgets::caption("");
    error.add_css_class("mj-error");
    error.set_visible(false);
    col.append(&error);
    col.append(&empty);
    col.append(&library);
    let hint = widgets::caption(HINT);
    hint.set_margin_top(6);
    widgets::follow_style(&hint, |h, s| h.set_visible(s == UiStyle::Console));
    col.append(&hint);

    let view = Rc::new(View {
        ctx: ctx.clone(),
        scenes: scenes.clone(),
        scene_canvases,
        library: library.clone(),
        items: RefCell::default(),
        loaded: Cell::new(false),
        empty,
        import: import.clone(),
        remove: remove.clone(),
        error,
        preview,
        caption,
        guard: Cell::new(false),
        scene_key: Cell::new(None),
        scene_token: Cell::new(0),
        preview_key: RefCell::new(None),
        preview_token: Cell::new(0),
        preview_failed: Cell::new(false),
    });
    view.library.set_visible(false);

    let v = view.clone();
    scenes.connect_selected_children_changed(move |flow| {
        if v.guard.get() {
            return;
        }
        let Some(id) = flow.selected_children().first().and_then(|c| SceneId::ALL.get(c.index().max(0) as usize))
        else {
            return;
        };
        if v.ctx.config.get().wallpaper.source != WallpaperSource::Scene(*id) {
            v.ctx.config.update(|cfg| select_scene(cfg, *id));
        }
    });
    let v = view.clone();
    library.connect_selected_children_changed(move |flow| {
        if v.guard.get() {
            return;
        }
        let Some(child) = flow.selected_children().into_iter().next() else { return };
        let Some(id) = v.items.borrow().get(child.index().max(0) as usize).map(|i| i.id.clone()) else { return };
        if v.ctx.config.get().wallpaper.source != WallpaperSource::Imported(id.clone()) {
            v.ctx.config.update(|cfg| select_imported(cfg, &id));
        }
    });
    let keys = gtk::EventControllerKey::new();
    let v = view.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gtk::gdk::Key::Delete && v.remove.is_sensitive() {
            v.remove_selected();
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    library.add_controller(keys);
    let v = view.clone();
    import.connect_clicked(move |_| v.choose_image());
    let v = view.clone();
    remove.connect_clicked(move |_| v.remove_selected());

    let weak = Rc::downgrade(&view);
    ctx.theme.connect_changed(move |_| {
        if let Some(v) = weak.upgrade() {
            v.refresh_scenes();
            v.refresh_preview();
        }
    });
    let weak = Rc::downgrade(&view);
    ctx.config.connect_changed(move |_| {
        if let Some(v) = weak.upgrade() {
            v.refresh_preview();
            v.sync();
        }
    });
    view.refresh();
    view.reload_library();

    let scaling = Segmented::new(&Scaling::ALL.map(|s| (None, s.label())));
    scaling.set_tooltips(&[
        "Scale to cover the screen, cropping the overflow",
        "Scale to fit inside the screen, leaving borders",
        "Stretch to the screen shape, ignoring proportions",
        "Show at its own size in the middle of the screen",
        "Repeat at its own size across the screen",
    ]);
    scaling.widget.set_hexpand(false);
    scaling.set_selected(Scaling::ALL.iter().position(|s| *s == ctx.config.get().wallpaper.scaling).unwrap_or(0));
    let c = ctx.clone();
    scaling.connect_selected(move |i| {
        let s = Scaling::ALL[i];
        c.config.update(|cfg| cfg.wallpaper.scaling = s);
    });
    let scaling_note = widgets::caption("");
    let seg = scaling.clone();
    let note_label = scaling_note.downgrade();
    let apply_scaling = move |cfg: &Config| {
        let scene = cfg.wallpaper.source.is_adaptive();
        seg.widget.set_sensitive(!scene);
        if let Some(i) = Scaling::ALL.iter().position(|s| *s == cfg.wallpaper.scaling) {
            seg.set_selected(i);
        }
        if let Some(n) = note_label.upgrade() {
            n.set_text(if scene {
                "Adaptive wallpapers always fill the screen. Scaling applies to imported images."
            } else {
                "Fit and Center leave a dark border around the image. Images are never tinted or filtered."
            });
        }
    };
    apply_scaling(&ctx.config.get());
    let scaling_row = row("Scaling", &scaling.widget, "");
    scaling_row.append(&scaling_note);
    form::on_config(ctx, &scaling.widget, move |_, cfg| apply_scaling(cfg));

    let login = row(
        "Show on login screen",
        &form::switch(ctx, |c| c.wallpaper.login_screen, |c, v| c.wallpaper.login_screen = v).widget,
        "Use this wallpaper behind the sign-in screen.",
    );
    group(col, "Display", &[scaling_row, login]);

    let fps =
        form::spin(ctx, (f64::from(MIN_FPS), f64::from(MAX_FPS), 1.0), 0, |c| f64::from(c.wallpaper.fps()), set_fps);
    let animation = group(
        col,
        "Animation",
        &[
            row(
                "Animate",
                &form::switch(ctx, |c| c.wallpaper.animate, |c, v| c.wallpaper.animate = v).widget,
                "Adaptive wallpapers move gently; off shows a still frame.",
            ),
            row("Frame rate", &fps, "Frames per second, 1 to 15. Lower uses less power."),
            row(
                "Pause on battery",
                &form::switch(ctx, |c| c.wallpaper.pause_on_battery, |c, v| c.wallpaper.pause_on_battery = v).widget,
                "Show a still frame while running on battery power.",
            ),
        ],
    );
    let apply_animation = |card: &gtk::Box, cfg: &Config| {
        let scene = cfg.wallpaper.source.is_adaptive();
        let rows = children(card);
        if let [animate, rate, battery] = rows.as_slice() {
            animate.set_sensitive(scene);
            rate.set_sensitive(scene && cfg.wallpaper.animate);
            battery.set_sensitive(scene && cfg.wallpaper.animate);
        }
    };
    apply_animation(&animation, &ctx.config.get());
    form::on_config(ctx, &animation, apply_animation);
    let animation_note = widgets::caption("Animation applies to adaptive wallpapers; imported images stay still.");
    animation_note.set_margin_top(6);
    col.append(&animation_note);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn imported(id: &str) -> WallpaperSource {
        WallpaperSource::Imported(id.to_owned())
    }

    #[test]
    fn wallpaper_changes_leave_the_interface_untouched() {
        let mut cfg = Config::default();
        cfg.apply_style(UiStyle::Console);
        cfg.appearance.font_size = 11.0;
        let before = cfg.appearance.clone();
        select_scene(&mut cfg, SceneId::RedwoodForestLight);
        assert_eq!(cfg.wallpaper.source, WallpaperSource::Scene(SceneId::RedwoodForestLight));
        select_imported(&mut cfg, "0123456789abcdef");
        assert_eq!(cfg.wallpaper.source, imported("0123456789abcdef"));
        remove_imported(&mut cfg, "0123456789abcdef");
        set_fps(&mut cfg, 3.0);
        assert_eq!(cfg.appearance, before);
    }

    #[test]
    fn removing_the_selected_image_falls_back_to_the_default_scene() {
        let mut cfg = Config::default();
        select_imported(&mut cfg, "0123456789abcdef");
        remove_imported(&mut cfg, "0123456789abcdef");
        assert_eq!(cfg.wallpaper.source, WallpaperSource::default());
    }

    #[test]
    fn removing_another_image_keeps_the_selection() {
        let mut cfg = Config::default();
        select_imported(&mut cfg, "0123456789abcdef");
        remove_imported(&mut cfg, "fedcba9876543210");
        assert_eq!(cfg.wallpaper.source, imported("0123456789abcdef"));
        select_scene(&mut cfg, SceneId::CliffVillageSea);
        remove_imported(&mut cfg, "0123456789abcdef");
        assert_eq!(cfg.wallpaper.source, WallpaperSource::Scene(SceneId::CliffVillageSea));
    }

    #[test]
    fn fps_is_clamped_to_the_supported_range() {
        let mut cfg = Config::default();
        for (input, expected) in [(0.0, MIN_FPS), (-4.0, MIN_FPS), (7.4, 7), (15.0, MAX_FPS), (240.0, MAX_FPS)] {
            set_fps(&mut cfg, input);
            assert_eq!(cfg.wallpaper.fps, expected);
            assert_eq!(cfg.wallpaper.fps(), expected);
        }
    }
}
