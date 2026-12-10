use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, glib};
use mojave_core::system::Geometry;
use mojave_core::window::{WindowRole, top_strut};
use mojave_ui::{Ctx, x11};

use crate::bar::Bar;

const SETTLE: Duration = Duration::from_millis(150);
const SHADOW_ROOM: i32 = 8;

struct Placer {
    ctx: Ctx,
    window: gtk::ApplicationWindow,
    bar: Rc<Bar>,
    pending: Cell<bool>,
}

impl Placer {
    fn schedule(self: &Rc<Self>) {
        if self.pending.replace(true) {
            return;
        }
        let p = self.clone();
        glib::timeout_add_local_once(SETTLE, move || {
            p.pending.set(false);
            p.place();
        });
    }

    fn place(&self) {
        let Some(display) = gdk::Display::default() else { return };
        let Some(monitor) = x11::primary_monitor(&display) else { return };
        let geo = monitor.geometry();
        let scale = monitor.scale_factor().max(1);
        let inset = self.ctx.theme.style().metrics().bar_inset as i32;
        let reserved = self.ctx.config.get().bar.height as i32 + inset;
        let height = if inset > 0 { reserved + SHADOW_ROOM } else { reserved };
        self.window.set_default_size(geo.width(), height);
        self.window.set_size_request(geo.width(), height);
        let area = x11::device_geometry(&monitor);
        self.bar.set_origin(area.x, area.y);
        let window = self.window.upcast_ref::<gtk::Window>();
        x11::move_resize(window, Geometry { height: (height * scale) as u32, ..area });

        let all: Vec<Geometry> =
            display.monitors().iter::<gdk::Monitor>().flatten().map(|m| x11::device_geometry(&m)).collect();
        let room = (reserved * scale) as u32;
        x11::set_strut(window, top_strut(Geometry { height: room, ..area }, &all));
        let wm = self.ctx.platform.wm.clone();
        glib::spawn_future_local(async move {
            match gtk::gio::spawn_blocking(move || wm.reserve_top(area, room)).await {
                Ok(Err(mojave_platform::PlatformError::Unsupported(_))) | Ok(Ok(())) | Err(_) => {}
                Ok(Err(e)) => eprintln!("mojave-shell: cannot reserve room for the bar: {e}"),
            }
        });
    }
}

pub fn follow(ctx: &Ctx, window: &gtk::ApplicationWindow, bar: &Rc<Bar>) {
    window.add_css_class("mj-bar-window");
    let composited = |w: &gtk::ApplicationWindow, d: &gdk::Display| {
        if d.is_composited() { w.add_css_class("composited") } else { w.remove_css_class("composited") }
    };
    if let Some(display) = gdk::Display::default() {
        composited(window, &display);
        let w = window.downgrade();
        display.connect_composited_notify(move |d| {
            if let Some(w) = w.upgrade() {
                composited(&w, d);
            }
        });
    }
    let placer =
        Rc::new(Placer { ctx: ctx.clone(), window: window.clone(), bar: bar.clone(), pending: Cell::new(false) });
    placer.place();
    let p = placer.clone();
    window.connect_realize(move |w| {
        x11::set_role(w.upcast_ref(), WindowRole::Dock);
        p.place();
    });
    let p = placer.clone();
    window.connect_map(move |_| p.schedule());

    if let Some(display) = gdk::Display::default() {
        let p = placer.clone();
        x11::on_monitors_changed(&display, move || p.schedule());
    }

    let p = placer.clone();
    let last_inset = Cell::new(ctx.theme.style().metrics().bar_inset);
    ctx.theme.connect_style(move |s| {
        if last_inset.replace(s.metrics().bar_inset) != s.metrics().bar_inset {
            p.schedule();
        }
    });
    let last = Cell::new(ctx.config.get().bar.height);
    ctx.config.connect_changed(move |cfg| {
        if last.replace(cfg.bar.height) != cfg.bar.height {
            placer.schedule();
        }
    });
}
