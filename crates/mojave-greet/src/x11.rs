use std::ffi::{CStr, c_int, c_long, c_uint, c_ulong, c_void};
use std::sync::LazyLock;

use gtk::gdk;
use gtk::glib::translate::{ToGlibPtr, from_glib_none};
use gtk::prelude::*;

type Window = c_ulong;
type Display = c_void;
type GdkDisplay = *mut gdk::ffi::GdkDisplay;

const CW_OVERRIDE_REDIRECT: c_ulong = 1 << 9;
const GRAB_MODE_ASYNC: c_int = 1;
const GRAB_SUCCESS: c_int = 0;
const CURRENT_TIME: c_ulong = 0;
const REVERT_TO_PARENT: c_int = 2;
const POINTER_EVENTS: c_uint = 0b111_1100;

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
    xid: unsafe extern "C" fn(*mut gdk::ffi::GdkSurface) -> Window,
    trap_push: unsafe extern "C" fn(GdkDisplay),
    trap_pop: unsafe extern "C" fn(GdkDisplay),
    change_attributes: unsafe extern "C" fn(*mut Display, Window, c_ulong, *mut SetWindowAttributes) -> c_int,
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
        trap_push: symbol(c"gdk_x11_display_error_trap_push")?,
        trap_pop: symbol(c"gdk_x11_display_error_trap_pop_ignored")?,
        change_attributes: symbol(c"XChangeWindowAttributes")?,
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

fn xlib() -> Option<&'static Xlib> {
    XLIB.as_ref()
}

pub fn is_x11(display: &gdk::Display) -> bool {
    display.type_().name().contains("X11")
}

fn x11(display: &gdk::Display) -> Option<&'static Xlib> {
    if is_x11(display) { xlib() } else { None }
}

pub fn primary_monitor(display: &gdk::Display) -> Option<gdk::Monitor> {
    let first = || display.monitors().item(0).and_downcast::<gdk::Monitor>();
    let Some(x) = x11(display) else { return first() };
    let ptr = unsafe { (x.primary)(display.to_glib_none().0) };
    if ptr.is_null() { first() } else { Some(unsafe { from_glib_none(ptr) }) }
}

fn trapped<T>(x: &Xlib, display: &gdk::Display, f: impl FnOnce(*mut Display) -> T) -> T {
    let gdk: GdkDisplay = display.to_glib_none().0;
    unsafe { (x.trap_push)(gdk) };
    let out = f(unsafe { (x.xdisplay)(gdk) });
    unsafe { (x.trap_pop)(gdk) };
    out
}

fn xid(x: &Xlib, window: &gtk::Window) -> Option<Window> {
    let surface = window.surface()?;
    Some(unsafe { (x.xid)(surface.to_glib_none().0) })
}

fn place(x: &Xlib, xdisplay: *mut Display, xid: Window, rect: &gdk::Rectangle, scale: i32) {
    let size = |v: i32| (v * scale).max(1) as c_uint;
    unsafe {
        (x.move_resize)(xdisplay, xid, rect.x() * scale, rect.y() * scale, size(rect.width()), size(rect.height()))
    };
}

pub fn unmanage(window: &gtk::Window, monitor: &gdk::Monitor) -> bool {
    let display = WidgetExt::display(window);
    let Some(x) = x11(&display) else { return false };
    let rect = monitor.geometry();
    window.set_default_size(rect.width(), rect.height());
    window.fullscreen_on_monitor(monitor);
    WidgetExt::realize(window);
    let Some(id) = xid(x, window) else { return false };
    let scale = window.surface().map_or(1, |s| s.scale_factor());
    trapped(x, &display, |xd| {
        let mut attrs: SetWindowAttributes = unsafe { std::mem::zeroed() };
        attrs.override_redirect = 1;
        unsafe { (x.change_attributes)(xd, id, CW_OVERRIDE_REDIRECT, &mut attrs) };
        place(x, xd, id, &rect, scale);
    });
    true
}

pub fn reposition(window: &gtk::Window, monitor: &gdk::Monitor) {
    let rect = monitor.geometry();
    let display = WidgetExt::display(window);
    let Some(x) = x11(&display) else { return };
    let Some(id) = xid(x, window) else { return };
    let scale = window.surface().map_or(1, |s| s.scale_factor());
    trapped(x, &display, |xd| {
        place(x, xd, id, &rect, scale);
        unsafe { (x.flush)(xd) };
    });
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
        Some(Seal { x, main: xid(x, main)?, display, covers: Vec::new() })
    }

    pub fn set_covers(&mut self, covers: &[gtk::Window]) {
        self.covers = covers.iter().filter_map(|w| xid(self.x, w)).collect();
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
            (x.flush)(xd);
            keyboard == GRAB_SUCCESS && pointer == GRAB_SUCCESS
        })
    }
}
