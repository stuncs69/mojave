use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::cairo::{Format, ImageSurface};
use gtk::glib;
use gtk::prelude::*;
use mojave_theme::{Appearance, wallpaper};

use crate::theme::ThemeController;

const MIN_FRAME: Duration = Duration::from_millis(66);

struct State {
    look: Appearance,
    rendered: Option<(i32, i32, Appearance)>,
    surface: Option<ImageSurface>,
    rgba: Vec<u8>,
    last: Instant,
    pending: bool,
}

#[derive(Clone)]
pub struct WallpaperView {
    pub widget: gtk::DrawingArea,
}

fn visibly_different(a: &Appearance, b: &Appearance) -> bool {
    a.palette != b.palette
        || a.sky != b.sky
        || (a.sun.elevation - b.sun.elevation).abs() > 0.002
        || (a.sun.progress - b.sun.progress).abs() > 0.002
}

impl WallpaperView {
    pub fn new(theme: &ThemeController) -> Self {
        let widget = gtk::DrawingArea::builder().hexpand(true).vexpand(true).can_target(false).build();
        let state = Rc::new(RefCell::new(State {
            look: theme.appearance(),
            rendered: None,
            surface: None,
            rgba: Vec::new(),
            last: Instant::now() - MIN_FRAME,
            pending: false,
        }));

        let st = state.clone();
        widget.set_draw_func(move |_, cr, w, h| {
            let mut s = st.borrow_mut();
            let look = s.look;
            if s.rendered.map(|(rw, rh, l)| rw != w || rh != h || visibly_different(&l, &look)).unwrap_or(true) {
                render_into(&mut s, look, w, h);
                s.rendered = Some((w, h, look));
                s.last = Instant::now();
            }
            if let Some(surface) = &s.surface {
                let _ = cr.set_source_surface(surface, 0.0, 0.0);
                let _ = cr.paint();
            }
        });

        let st = state.clone();
        let weak = widget.downgrade();
        theme.connect_changed(move |look| {
            let mut s = st.borrow_mut();
            if !visibly_different(&s.look, look) {
                return;
            }
            s.look = *look;
            if s.pending {
                return;
            }
            let wait = MIN_FRAME.saturating_sub(s.last.elapsed());
            s.pending = true;
            let st2 = st.clone();
            let weak = weak.clone();
            glib::timeout_add_local_once(wait, move || {
                st2.borrow_mut().pending = false;
                if let Some(w) = weak.upgrade() {
                    w.queue_draw();
                }
            });
        });
        Self { widget }
    }
}

fn render_into(s: &mut State, look: Appearance, w: i32, h: i32) {
    if w <= 0 || h <= 0 {
        return;
    }
    wallpaper::render(&look, w as u32, h as u32, &mut s.rgba);
    let reuse = s.surface.as_ref().is_some_and(|x| x.width() == w && x.height() == h);
    if !reuse {
        s.surface = ImageSurface::create(Format::Rgb24, w, h).ok();
    }
    let Some(surface) = s.surface.as_mut() else { return };
    let stride = surface.stride() as usize;
    let src = &s.rgba;
    let Ok(mut data) = surface.data() else { return };
    for y in 0..h as usize {
        let row = &mut data[y * stride..y * stride + w as usize * 4];
        let srow = &src[y * w as usize * 4..(y + 1) * w as usize * 4];
        for (d, p) in row.as_chunks_mut::<4>().0.iter_mut().zip(srow.as_chunks::<4>().0) {
            let px = (u32::from(p[0]) << 16) | (u32::from(p[1]) << 8) | u32::from(p[2]);
            d.copy_from_slice(&px.to_ne_bytes());
        }
    }
}
