use std::ffi::{CStr, c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::rc::Rc;
use std::sync::LazyLock;

use gtk::gdk;
use gtk::glib::translate::{ToGlibPtr, from_glib_none};
use gtk::prelude::*;
use mojave_core::system::Geometry;
use mojave_core::window::WindowRole;

type Window = c_ulong;
type Atom = c_ulong;
type Display = c_void;
type GdkDisplay = *mut gdk::ffi::GdkDisplay;
type GdkSurface = *mut gdk::ffi::GdkSurface;

const CW_OVERRIDE_REDIRECT: c_ulong = 1 << 9;
const GRAB_MODE_ASYNC: c_int = 1;
const GRAB_SUCCESS: c_int = 0;
const CURRENT_TIME: c_ulong = 0;
const REVERT_TO_PARENT: c_int = 2;
const POINTER_EVENTS: c_uint = 0b111_1100;
const PROP_MODE_REPLACE: c_int = 0;
const XA_ATOM: Atom = 4;
const XA_CARDINAL: Atom = 6;

#[repr(C)]
struct SetWindowAttributes {
    background_pixmap: c_ulong,
    background_pixel: c_ulong,
    border_pixmap: c_ulong,
    border_pixel: c_ulong,
    bit_gravity: c_int,
    win_gravity: c_int,
    backing_store: c_int,
    backing_planes: c_ulong,
    backing_pixel: c_ulong,
    save_under: c_int,
    event_mask: c_long,
    do_not_propagate_mask: c_long,
    override_redirect: c_int,
    colormap: c_ulong,
    cursor: c_ulong,
}

struct Xlib {
    primary: unsafe extern "C" fn(GdkDisplay) -> *mut gdk::ffi::GdkMonitor,
    xdisplay: unsafe extern "C" fn(GdkDisplay) -> *mut Display,
    xid: unsafe extern "C" fn(GdkSurface) -> Window,
    atom: unsafe extern "C" fn(GdkDisplay, *const c_char) -> Atom,
    skip_taskbar: unsafe extern "C" fn(GdkSurface, c_int),
    skip_pager: unsafe extern "C" fn(GdkSurface, c_int),
    trap_push: unsafe extern "C" fn(GdkDisplay),
    trap_pop: unsafe extern "C" fn(GdkDisplay),
    change_property: unsafe extern "C" fn(*mut Display, Window, Atom, Atom, c_int, c_int, *const u8, c_int) -> c_int,
    delete_property: unsafe extern "C" fn(*mut Display, Window, Atom) -> c_int,
    change_attributes: unsafe extern "C" fn(*mut Display, Window, c_ulong, *mut SetWindowAttributes) -> c_int,
    move_window: unsafe extern "C" fn(*mut Display, Window, c_int, c_int) -> c_int,
    move_resize: unsafe extern "C" fn(*mut Display, Window, c_int, c_int, c_uint, c_uint) -> c_int,
    raise: unsafe extern "C" fn(*mut Display, Window) -> c_int,
    grab_keyboard: unsafe extern "C" fn(*mut Display, Window, c_int, c_int, c_int, c_ulong) -> c_int,
    grab_pointer:
        unsafe extern "C" fn(*mut Display, Window, c_int, c_uint, c_int, c_int, Window, c_ulong, c_ulong) -> c_int,
    set_focus: unsafe extern "C" fn(*mut Display, Window, c_int, c_ulong) -> c_int,
    get_focus: unsafe extern "C" fn(*mut Display, *mut Window, *mut c_int) -> c_int,
    query_tree:
        unsafe extern "C" fn(*mut Display, Window, *mut Window, *mut Window, *mut *mut Window, *mut c_uint) -> c_int,
    root: unsafe extern "C" fn(*mut Display) -> Window,
    free: unsafe extern "C" fn(*mut c_void) -> c_int,
    flush: unsafe extern "C" fn(*mut Display) -> c_int,
}

unsafe fn symbol<T: Copy>(name: &CStr) -> Option<T> {
    debug_assert_eq!(size_of::<T>(), size_of::<*mut c_void>());
    let ptr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    (!ptr.is_null()).then(|| unsafe { std::mem::transmute_copy(&ptr) })
}

static XLIB: LazyLock<Option<Xlib>> = LazyLock::new(|| unsafe {
    Some(Xlib {
        primary: symbol(c"gdk_x11_display_get_primary_monitor")?,
        xdisplay: symbol(c"gdk_x11_display_get_xdisplay")?,
        xid: symbol(c"gdk_x11_surface_get_xid")?,
        atom: symbol(c"gdk_x11_get_xatom_by_name_for_display")?,
        skip_taskbar: symbol(c"gdk_x11_surface_set_skip_taskbar_hint")?,
        skip_pager: symbol(c"gdk_x11_surface_set_skip_pager_hint")?,
        trap_push: symbol(c"gdk_x11_display_error_trap_push")?,
        trap_pop: symbol(c"gdk_x11_display_error_trap_pop_ignored")?,
        change_property: symbol(c"XChangeProperty")?,
        delete_property: symbol(c"XDeleteProperty")?,
        change_attributes: symbol(c"XChangeWindowAttributes")?,
        move_window: symbol(c"XMoveWindow")?,
        move_resize: symbol(c"XMoveResizeWindow")?,
        raise: symbol(c"XRaiseWindow")?,
        grab_keyboard: symbol(c"XGrabKeyboard")?,
        grab_pointer: symbol(c"XGrabPointer")?,
        set_focus: symbol(c"XSetInputFocus")?,
        get_focus: symbol(c"XGetInputFocus")?,
        query_tree: symbol(c"XQueryTree")?,
        root: symbol(c"XDefaultRootWindow")?,
        free: symbol(c"XFree")?,
        flush: symbol(c"XFlush")?,
    })
});

pub fn is_x11(display: &gdk::Display) -> bool {
    display.type_().name().contains("X11")
}

fn x11(display: &gdk::Display) -> Option<&'static Xlib> {
    if is_x11(display) { XLIB.as_ref() } else { None }
}

pub fn primary_monitor(display: &gdk::Display) -> Option<gdk::Monitor> {
    let first = || display.monitors().item(0).and_downcast::<gdk::Monitor>();
    let Some(x) = x11(display) else { return first() };
    let ptr = unsafe { (x.primary)(display.to_glib_none().0) };
    if ptr.is_null() { first() } else { Some(unsafe { from_glib_none(ptr) }) }
}

pub fn device_geometry(monitor: &gdk::Monitor) -> Geometry {
    let (r, s) = (monitor.geometry(), monitor.scale_factor().max(1));
    Geometry {
        x: r.x() * s,
        y: r.y() * s,
        width: (r.width() * s).max(1) as u32,
        height: (r.height() * s).max(1) as u32,
    }
}

pub fn on_monitors_changed(display: &gdk::Display, f: impl Fn() + 'static) {
    let pending = Rc::new(std::cell::Cell::new(false));
    let f = Rc::new(f);
    let f: Rc<dyn Fn()> = Rc::new(move || {
        if pending.replace(true) {
            return;
        }
        let (pending, f) = (pending.clone(), f.clone());
        gtk::glib::idle_add_local_once(move || {
            pending.set(false);
            f();
        });
    });
    let watch = {
        let f = f.clone();
        move |m: &gdk::Monitor| {
            let g = f.clone();
            m.connect_geometry_notify(move |_| g());
            let g = f.clone();
            m.connect_scale_factor_notify(move |_| g());
        }
    };
    let monitors = display.monitors();
    for m in monitors.iter::<gdk::Monitor>().flatten() {
        watch(&m);
    }
    monitors.connect_items_changed(move |list, position, _, added| {
        for i in position..position + added {
            if let Some(m) = list.item(i).and_downcast::<gdk::Monitor>() {
                watch(&m);
            }
        }
        f();
    });
}

fn trapped<T>(x: &Xlib, display: &gdk::Display, f: impl FnOnce(*mut Display) -> T) -> T {
    let gdk: GdkDisplay = display.to_glib_none().0;
    unsafe { (x.trap_push)(gdk) };
    let xd = unsafe { (x.xdisplay)(gdk) };
    let out = f(xd);
    unsafe {
        (x.flush)(xd);
        (x.trap_pop)(gdk);
    }
    out
}

fn surface_xid(x: &Xlib, window: &gtk::Window) -> Option<(gdk::Surface, Window)> {
    let surface = window.surface()?;
    let id = unsafe { (x.xid)(surface.to_glib_none().0) };
    (id != 0).then_some((surface, id))
}

fn with_window<T>(window: &gtk::Window, f: impl FnOnce(&Xlib, *mut Display, Window, &gdk::Surface) -> T) -> Option<T> {
    let display = WidgetExt::display(window);
    let x = x11(&display)?;
    let (surface, id) = surface_xid(x, window)?;
    Some(trapped(x, &display, |xd| f(x, xd, id, &surface)))
}

pub fn set_role(window: &gtk::Window, role: WindowRole) {
    with_window(window, |x, xd, id, surface| {
        let gdk: GdkDisplay = surface.display().to_glib_none().0;
        if let Some(name) = role.window_type() {
            let name = std::ffi::CString::new(name).expect("atom names have no NUL");
            let (property, value) =
                unsafe { ((x.atom)(gdk, c"_NET_WM_WINDOW_TYPE".as_ptr()), (x.atom)(gdk, name.as_ptr()) as c_long) };
            unsafe {
                (x.change_property)(xd, id, property, XA_ATOM, 32, PROP_MODE_REPLACE, (&raw const value).cast(), 1)
            };
        }
        if !role.listed() {
            let s: GdkSurface = surface.to_glib_none().0;
            unsafe {
                (x.skip_taskbar)(s, 1);
                (x.skip_pager)(s, 1);
            }
        }
    });
}

pub fn set_strut(window: &gtk::Window, strut: Option<[u32; 12]>) {
    with_window(window, |x, xd, id, surface| {
        let gdk: GdkDisplay = surface.display().to_glib_none().0;
        let (partial, plain) =
            unsafe { ((x.atom)(gdk, c"_NET_WM_STRUT_PARTIAL".as_ptr()), (x.atom)(gdk, c"_NET_WM_STRUT".as_ptr())) };
        match strut {
            Some(values) => {
                let longs = values.map(c_long::from);
                unsafe {
                    (x.change_property)(xd, id, partial, XA_CARDINAL, 32, PROP_MODE_REPLACE, longs.as_ptr().cast(), 12);
                    (x.change_property)(xd, id, plain, XA_CARDINAL, 32, PROP_MODE_REPLACE, longs.as_ptr().cast(), 4);
                }
            }
            None => unsafe {
                (x.delete_property)(xd, id, partial);
                (x.delete_property)(xd, id, plain);
            },
        }
    });
}

pub fn move_resize(window: &gtk::Window, rect: Geometry) {
    with_window(window, |x, xd, id, _| unsafe {
        (x.move_resize)(xd, id, rect.x, rect.y, rect.width.max(1), rect.height.max(1));
    });
}

pub fn move_to(window: &gtk::Window, (left, top): (i32, i32)) {
    with_window(window, |x, xd, id, _| unsafe {
        (x.move_window)(xd, id, left, top);
    });
}

pub fn unmanage(window: &gtk::Window, monitor: &gdk::Monitor) -> bool {
    let display = WidgetExt::display(window);
    if x11(&display).is_none() {
        return false;
    }
    let rect = monitor.geometry();
    window.set_default_size(rect.width(), rect.height());
    window.fullscreen_on_monitor(monitor);
    WidgetExt::realize(window);
    let geometry = device_geometry(monitor);
    with_window(window, |x, xd, id, _| {
        let mut attrs: SetWindowAttributes = unsafe { std::mem::zeroed() };
        attrs.override_redirect = 1;
        unsafe {
            (x.change_attributes)(xd, id, CW_OVERRIDE_REDIRECT, &mut attrs);
            (x.move_resize)(xd, id, geometry.x, geometry.y, geometry.width, geometry.height);
        }
    })
    .is_some()
}

pub fn reposition(window: &gtk::Window, monitor: &gdk::Monitor) {
    let rect = monitor.geometry();
    window.set_default_size(rect.width(), rect.height());
    move_resize(window, device_geometry(monitor));
}

pub struct Seal {
    x: &'static Xlib,
    display: gdk::Display,
    main: Window,
    covers: Vec<Window>,
}

impl Seal {
    pub fn new(main: &gtk::Window) -> Option<Seal> {
        let display = WidgetExt::display(main);
        let x = x11(&display)?;
        Some(Seal { x, main: surface_xid(x, main)?.1, display, covers: Vec::new() })
    }

    pub fn set_covers(&mut self, covers: &[gtk::Window]) {
        self.covers = covers.iter().filter_map(|w| surface_xid(self.x, w).map(|(_, id)| id)).collect();
    }

    fn ours(&self, w: Window) -> bool {
        w == self.main || self.covers.contains(&w)
    }

    fn obscured(&self, xd: *mut Display) -> bool {
        let x = self.x;
        let (mut root, mut parent, mut children, mut n) = (0, 0, std::ptr::null_mut(), 0);
        if unsafe { (x.query_tree)(xd, (x.root)(xd), &mut root, &mut parent, &mut children, &mut n) } == 0 {
            return true;
        }
        if children.is_null() {
            return false;
        }
        let stack = unsafe { std::slice::from_raw_parts(children, n as usize) };
        let obscured =
            stack.iter().position(|&w| self.ours(w)).is_some_and(|i| stack[i..].iter().any(|&w| !self.ours(w)));
        unsafe { (x.free)(children.cast()) };
        obscured
    }

    pub fn tick(&self) -> bool {
        let x = self.x;
        trapped(x, &self.display, |xd| unsafe {
            let keyboard = (x.grab_keyboard)(xd, self.main, 1, GRAB_MODE_ASYNC, GRAB_MODE_ASYNC, CURRENT_TIME);
            let pointer = (x.grab_pointer)(
                xd,
                self.main,
                1,
                POINTER_EVENTS,
                GRAB_MODE_ASYNC,
                GRAB_MODE_ASYNC,
                0,
                0,
                CURRENT_TIME,
            );
            if self.obscured(xd) {
                for &w in &self.covers {
                    (x.raise)(xd, w);
                }
                (x.raise)(xd, self.main);
            }
            let (mut focus, mut revert) = (0, 0);
            (x.get_focus)(xd, &mut focus, &mut revert);
            if focus != self.main {
                (x.set_focus)(xd, self.main, REVERT_TO_PARENT, CURRENT_TIME);
            }
            keyboard == GRAB_SUCCESS && pointer == GRAB_SUCCESS
        })
    }
}
