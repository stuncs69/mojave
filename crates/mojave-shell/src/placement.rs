use std::cell::Cell;
use std::ffi::{CStr, c_int, c_uint, c_ulong, c_void};
use std::rc::Rc;
use std::time::Duration;

use gtk::glib::translate::{FromGlibPtrNone, ToGlibPtr};
use gtk::prelude::*;
use gtk::{gdk, glib};
use mojave_ui::Ctx;

use crate::bar::Bar;

type PrimaryMonitorFn = unsafe extern "C" fn(*mut gdk::ffi::GdkDisplay) -> *mut gdk::ffi::GdkMonitor;
type XDisplayFn = unsafe extern "C" fn(*mut gdk::ffi::GdkDisplay) -> *mut c_void;
type XidFn = unsafe extern "C" fn(*mut gdk::ffi::GdkSurface) -> c_ulong;
type MoveResizeFn = unsafe extern "C" fn(*mut c_void, c_ulong, c_int, c_int, c_uint, c_uint) -> c_int;

const SETTLE: Duration = Duration::from_millis(150);
const SHADOW_ROOM: i32 = 8;

fn symbol<T>(name: &CStr) -> Option<T> {
    let ptr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    (!ptr.is_null()).then(|| unsafe { std::mem::transmute_copy(&ptr) })
}

fn is_x11(display: &gdk::Display) -> bool {
    display.type_().name().contains("X11")
}

fn primary_monitor(display: &gdk::Display) -> Option<gdk::Monitor> {
    let first = || display.monitors().item(0).and_downcast::<gdk::Monitor>();
    let Some(get) =
        is_x11(display).then(|| symbol::<PrimaryMonitorFn>(c"gdk_x11_display_get_primary_monitor")).flatten()
    else {
        return first();
    };
    let ptr = unsafe { get(display.to_glib_none().0) };
    if ptr.is_null() { first() } else { Some(unsafe { gdk::Monitor::from_glib_none(ptr) }) }
}

fn move_resize(window: &gtk::Window, x: i32, y: i32, width: i32, height: i32) {
    let Some(surface) = window.surface() else { return };
    let display = surface.display();
    if !is_x11(&display) {
        return;
    }
    let (Some(xdisplay), Some(xid), Some(move_resize)) = (
        symbol::<XDisplayFn>(c"gdk_x11_display_get_xdisplay"),
        symbol::<XidFn>(c"gdk_x11_surface_get_xid"),
        symbol::<MoveResizeFn>(c"XMoveResizeWindow"),
    ) else {
        return;
    };
    unsafe {
        let dpy = xdisplay(display.to_glib_none().0);
        let id = xid(surface.to_glib_none().0);
        if !dpy.is_null() && id != 0 {
            move_resize(dpy, id, x, y, width.max(1) as c_uint, height.max(1) as c_uint);
        }
    }
    display.flush();
}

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
        let Some(monitor) = primary_monitor(&display) else { return };
        let geo = monitor.geometry();
        let scale = monitor.scale_factor();
        let inset = self.ctx.theme.style().metrics().bar_inset as i32;
        let reserved = self.ctx.config.get().bar.height as i32 + inset;
        let height = if inset > 0 { reserved + SHADOW_ROOM } else { reserved };
        self.window.set_default_size(geo.width(), height);
        self.window.set_size_request(geo.width(), height);
        self.bar.set_origin(geo.x() * scale, geo.y() * scale);
        move_resize(self.window.upcast_ref(), geo.x() * scale, geo.y() * scale, geo.width() * scale, height * scale);

        let Some(name) = monitor.connector() else { return };
        let wm = self.ctx.platform.wm.clone();
        let padding = (reserved * scale) as u32;
        glib::spawn_future_local(async move {
            match gtk::gio::spawn_blocking(move || wm.reserve_top(&name, padding)).await {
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
    window.connect_realize(move |_| p.place());
    let p = placer.clone();
    window.connect_map(move |_| p.schedule());

    let Some(display) = gdk::Display::default() else { return };
    let watch_monitor = {
        let p = placer.clone();
        move |m: &gdk::Monitor| {
            let p = p.clone();
            m.connect_geometry_notify(move |_| p.schedule());
        }
    };
    let monitors = display.monitors();
    for m in monitors.iter::<gdk::Monitor>().flatten() {
        watch_monitor(&m);
    }
    let p = placer.clone();
    monitors.connect_items_changed(move |list, position, _, added| {
        for i in position..position + added {
            if let Some(m) = list.item(i).and_downcast::<gdk::Monitor>() {
                watch_monitor(&m);
            }
        }
        p.schedule();
    });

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
