use std::ffi::{CStr, CString, c_char, c_int, c_long, c_uchar, c_uint, c_ulong, c_void};
use std::mem;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use mojave_core::system::{Geometry, Monitor, Screen};

use crate::{PlatformError, Result};

type Display = c_void;
type Window = c_ulong;
type Atom = c_ulong;

const ZPIXMAP: c_int = 2;
const LSB_FIRST: c_int = 0;
const PROP_MODE_REPLACE: c_int = 0;
const RETAIN_PERMANENT: c_int = 1;
const ANY_PROPERTY_TYPE: Atom = 0;
const XA_ATOM: Atom = 4;
const XA_CARDINAL: Atom = 6;
const XA_PIXMAP: Atom = 20;
const IS_VIEWABLE: c_int = 2;
const SUCCESS: c_int = 0;
const RR_SCREEN_CHANGE_NOTIFY_MASK: c_int = 1;
const RR_CRTC_CHANGE_NOTIFY_MASK: c_int = 2;
const RR_OUTPUT_CHANGE_NOTIFY_MASK: c_int = 4;

#[repr(C)]
struct XImage {
    width: c_int,
    height: c_int,
    xoffset: c_int,
    format: c_int,
    data: *mut c_char,
    byte_order: c_int,
    bitmap_unit: c_int,
    bitmap_bit_order: c_int,
    bitmap_pad: c_int,
    depth: c_int,
    bytes_per_line: c_int,
    bits_per_pixel: c_int,
    red_mask: c_ulong,
    green_mask: c_ulong,
    blue_mask: c_ulong,
}

#[repr(C)]
struct XWindowAttributes {
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    border_width: c_int,
    depth: c_int,
    visual: *mut c_void,
    root: Window,
    class: c_int,
    bit_gravity: c_int,
    win_gravity: c_int,
    backing_store: c_int,
    backing_planes: c_ulong,
    backing_pixel: c_ulong,
    save_under: c_int,
    colormap: c_ulong,
    map_installed: c_int,
    map_state: c_int,
    all_event_masks: c_long,
    your_event_mask: c_long,
    do_not_propagate_mask: c_long,
    override_redirect: c_int,
    screen: *mut c_void,
}

#[repr(C)]
struct XClassHint {
    res_name: *mut c_char,
    res_class: *mut c_char,
}

#[repr(C)]
struct XErrorEvent {
    kind: c_int,
    display: *mut Display,
    resource: c_ulong,
    serial: c_ulong,
    error_code: c_uchar,
    request_code: c_uchar,
    minor_code: c_uchar,
}

#[repr(C)]
struct XRRMonitorInfo {
    name: Atom,
    primary: c_int,
    automatic: c_int,
    noutput: c_int,
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    mwidth: c_int,
    mheight: c_int,
    outputs: *mut c_ulong,
}

#[allow(dead_code)]
#[repr(C)]
struct ScreenSaverInfo {
    window: Window,
    state: c_int,
    kind: c_int,
    til_or_since: c_ulong,
    idle: c_ulong,
    event_mask: c_ulong,
}

type XEvent = [c_long; 24];
type ErrorHandler = unsafe extern "C" fn(*mut Display, *mut XErrorEvent) -> c_int;

struct Xlib {
    open: unsafe extern "C" fn(*const c_char) -> *mut Display,
    close: unsafe extern "C" fn(*mut Display) -> c_int,
    root: unsafe extern "C" fn(*mut Display) -> Window,
    default_screen: unsafe extern "C" fn(*mut Display) -> c_int,
    default_depth: unsafe extern "C" fn(*mut Display, c_int) -> c_int,
    default_visual: unsafe extern "C" fn(*mut Display, c_int) -> *mut c_void,
    display_width: unsafe extern "C" fn(*mut Display, c_int) -> c_int,
    display_height: unsafe extern "C" fn(*mut Display, c_int) -> c_int,
    create_pixmap: unsafe extern "C" fn(*mut Display, Window, c_uint, c_uint, c_uint) -> c_ulong,
    create_image: unsafe extern "C" fn(
        *mut Display,
        *mut c_void,
        c_uint,
        c_int,
        c_int,
        *mut c_char,
        c_uint,
        c_uint,
        c_int,
        c_int,
    ) -> *mut XImage,
    put_image: unsafe extern "C" fn(
        *mut Display,
        c_ulong,
        *mut c_void,
        *mut XImage,
        c_int,
        c_int,
        c_int,
        c_int,
        c_uint,
        c_uint,
    ) -> c_int,
    destroy_image: unsafe extern "C" fn(*mut XImage) -> c_int,
    create_gc: unsafe extern "C" fn(*mut Display, c_ulong, c_ulong, *mut c_void) -> *mut c_void,
    free_gc: unsafe extern "C" fn(*mut Display, *mut c_void) -> c_int,
    intern_atom: unsafe extern "C" fn(*mut Display, *const c_char, c_int) -> Atom,
    atom_name: unsafe extern "C" fn(*mut Display, Atom) -> *mut c_char,
    get_property: unsafe extern "C" fn(
        *mut Display,
        Window,
        Atom,
        c_long,
        c_long,
        c_int,
        Atom,
        *mut Atom,
        *mut c_int,
        *mut c_ulong,
        *mut c_ulong,
        *mut *mut c_uchar,
    ) -> c_int,
    change_property:
        unsafe extern "C" fn(*mut Display, Window, Atom, Atom, c_int, c_int, *const c_uchar, c_int) -> c_int,
    kill_client: unsafe extern "C" fn(*mut Display, c_ulong) -> c_int,
    set_background_pixmap: unsafe extern "C" fn(*mut Display, Window, c_ulong) -> c_int,
    clear_window: unsafe extern "C" fn(*mut Display, Window) -> c_int,
    set_close_down_mode: unsafe extern "C" fn(*mut Display, c_int) -> c_int,
    sync: unsafe extern "C" fn(*mut Display, c_int) -> c_int,
    free: unsafe extern "C" fn(*mut c_void) -> c_int,
    query_extension: unsafe extern "C" fn(*mut Display, *const c_char, *mut c_int, *mut c_int, *mut c_int) -> c_int,
    query_tree:
        unsafe extern "C" fn(*mut Display, Window, *mut Window, *mut Window, *mut *mut Window, *mut c_uint) -> c_int,
    window_attributes: unsafe extern "C" fn(*mut Display, Window, *mut XWindowAttributes) -> c_int,
    class_hint: unsafe extern "C" fn(*mut Display, Window, *mut XClassHint) -> c_int,
    next_event: unsafe extern "C" fn(*mut Display, *mut XEvent) -> c_int,
    rr: Option<Randr>,
    xss: Option<Xss>,
}

struct Randr {
    query_extension: unsafe extern "C" fn(*mut Display, *mut c_int, *mut c_int) -> c_int,
    select_input: unsafe extern "C" fn(*mut Display, Window, c_int),
    get_monitors: unsafe extern "C" fn(*mut Display, Window, c_int, *mut c_int) -> *mut XRRMonitorInfo,
    free_monitors: unsafe extern "C" fn(*mut XRRMonitorInfo),
    update_configuration: unsafe extern "C" fn(*mut XEvent) -> c_int,
}

struct Xss {
    alloc: unsafe extern "C" fn() -> *mut ScreenSaverInfo,
    query: unsafe extern "C" fn(*mut Display, Window, *mut ScreenSaverInfo) -> c_int,
}

unsafe fn library(name: &CStr) -> Option<*mut c_void> {
    let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW) };
    (!handle.is_null()).then_some(handle)
}

unsafe fn symbol<T: Copy>(handle: *mut c_void, name: &CStr) -> Option<T> {
    debug_assert_eq!(mem::size_of::<T>(), mem::size_of::<*mut c_void>());
    let ptr = unsafe { libc::dlsym(handle, name.as_ptr()) };
    (!ptr.is_null()).then(|| unsafe { mem::transmute_copy(&ptr) })
}

static LAST_ERROR: AtomicU8 = AtomicU8::new(0);

unsafe extern "C" fn record_error(_: *mut Display, event: *mut XErrorEvent) -> c_int {
    LAST_ERROR.store(unsafe { (*event).error_code }.max(1), Ordering::Relaxed);
    0
}

static XLIB: LazyLock<Option<Xlib>> = LazyLock::new(|| unsafe { load() });

unsafe fn load() -> Option<Xlib> {
    unsafe {
        let x = library(c"libX11.so.6")?;
        let init_threads: unsafe extern "C" fn() -> c_int = symbol(x, c"XInitThreads")?;
        init_threads();
        let set_error_handler: unsafe extern "C" fn(Option<ErrorHandler>) -> Option<ErrorHandler> =
            symbol(x, c"XSetErrorHandler")?;
        set_error_handler(Some(record_error));
        let rr = library(c"libXrandr.so.2").and_then(|h| {
            Some(Randr {
                query_extension: symbol(h, c"XRRQueryExtension")?,
                select_input: symbol(h, c"XRRSelectInput")?,
                get_monitors: symbol(h, c"XRRGetMonitors")?,
                free_monitors: symbol(h, c"XRRFreeMonitors")?,
                update_configuration: symbol(h, c"XRRUpdateConfiguration")?,
            })
        });
        let xss = library(c"libXss.so.1").and_then(|h| {
            Some(Xss { alloc: symbol(h, c"XScreenSaverAllocInfo")?, query: symbol(h, c"XScreenSaverQueryInfo")? })
        });
        Some(Xlib {
            open: symbol(x, c"XOpenDisplay")?,
            close: symbol(x, c"XCloseDisplay")?,
            root: symbol(x, c"XDefaultRootWindow")?,
            default_screen: symbol(x, c"XDefaultScreen")?,
            default_depth: symbol(x, c"XDefaultDepth")?,
            default_visual: symbol(x, c"XDefaultVisual")?,
            display_width: symbol(x, c"XDisplayWidth")?,
            display_height: symbol(x, c"XDisplayHeight")?,
            create_pixmap: symbol(x, c"XCreatePixmap")?,
            create_image: symbol(x, c"XCreateImage")?,
            put_image: symbol(x, c"XPutImage")?,
            destroy_image: symbol(x, c"XDestroyImage")?,
            create_gc: symbol(x, c"XCreateGC")?,
            free_gc: symbol(x, c"XFreeGC")?,
            intern_atom: symbol(x, c"XInternAtom")?,
            atom_name: symbol(x, c"XGetAtomName")?,
            get_property: symbol(x, c"XGetWindowProperty")?,
            change_property: symbol(x, c"XChangeProperty")?,
            kill_client: symbol(x, c"XKillClient")?,
            set_background_pixmap: symbol(x, c"XSetWindowBackgroundPixmap")?,
            clear_window: symbol(x, c"XClearWindow")?,
            set_close_down_mode: symbol(x, c"XSetCloseDownMode")?,
            sync: symbol(x, c"XSync")?,
            free: symbol(x, c"XFree")?,
            query_extension: symbol(x, c"XQueryExtension")?,
            query_tree: symbol(x, c"XQueryTree")?,
            window_attributes: symbol(x, c"XGetWindowAttributes")?,
            class_hint: symbol(x, c"XGetClassHint")?,
            next_event: symbol(x, c"XNextEvent")?,
            rr,
            xss,
        })
    }
}

fn xlib() -> Result<&'static Xlib> {
    XLIB.as_ref().ok_or(PlatformError::Unsupported("X11 (libX11.so.6 not found)"))
}

struct Conn {
    x: &'static Xlib,
    dpy: *mut Display,
    screen: c_int,
    root: Window,
}

impl Conn {
    fn open() -> Result<Conn> {
        let x = xlib()?;
        let dpy = unsafe { (x.open)(ptr::null()) };
        if dpy.is_null() {
            return Err(PlatformError::Command("cannot open the X display (is DISPLAY set?)".into()));
        }
        let screen = unsafe { (x.default_screen)(dpy) };
        Ok(Conn { x, dpy, screen, root: unsafe { (x.root)(dpy) } })
    }

    fn atom(&self, name: &CStr) -> Atom {
        unsafe { (self.x.intern_atom)(self.dpy, name.as_ptr(), 0) }
    }

    fn atom_name(&self, atom: Atom) -> String {
        let p = unsafe { (self.x.atom_name)(self.dpy, atom) };
        if p.is_null() {
            return String::new();
        }
        let name = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
        unsafe { (self.x.free)(p.cast()) };
        name
    }

    fn longs(&self, window: Window, property: Atom) -> Option<(Atom, Vec<c_ulong>)> {
        let (mut kind, mut format, mut n, mut after, mut data) = (0, 0, 0, 0, ptr::null_mut());
        let status = unsafe {
            (self.x.get_property)(
                self.dpy,
                window,
                property,
                0,
                1024,
                0,
                ANY_PROPERTY_TYPE,
                &mut kind,
                &mut format,
                &mut n,
                &mut after,
                &mut data,
            )
        };
        if status != SUCCESS || data.is_null() {
            return None;
        }
        let values =
            (format == 32).then(|| unsafe { std::slice::from_raw_parts(data.cast::<c_ulong>(), n as usize) }.to_vec());
        unsafe { (self.x.free)(data.cast()) };
        values.map(|v| (kind, v))
    }

    fn screen(&self) -> Screen {
        let x = self.x;
        let (width, height) = unsafe {
            (
                (x.display_width)(self.dpy, self.screen).max(1) as u32,
                (x.display_height)(self.dpy, self.screen).max(1) as u32,
            )
        };
        let mut screen = Screen { width, height, monitors: Vec::new() };
        if let Some(rr) = &x.rr
            && self.has_randr()
        {
            let mut n = 0;
            let list = unsafe { (rr.get_monitors)(self.dpy, self.root, 1, &mut n) };
            if !list.is_null() {
                for m in unsafe { std::slice::from_raw_parts(list, n.max(0) as usize) } {
                    if m.width <= 0 || m.height <= 0 {
                        continue;
                    }
                    screen.monitors.push(Monitor {
                        name: self.atom_name(m.name),
                        primary: m.primary != 0,
                        geometry: Geometry { x: m.x, y: m.y, width: m.width as u32, height: m.height as u32 },
                    });
                }
                unsafe { (rr.free_monitors)(list) };
            }
        }
        if screen.monitors.is_empty() {
            return Screen::single(width, height);
        }
        screen
    }

    fn has_randr(&self) -> bool {
        let Some(rr) = &self.x.rr else { return false };
        let (mut event, mut error) = (0, 0);
        unsafe { (rr.query_extension)(self.dpy, &mut event, &mut error) != 0 }
    }

    fn sync(&self) -> Result<()> {
        LAST_ERROR.store(0, Ordering::Relaxed);
        unsafe { (self.x.sync)(self.dpy, 0) };
        match LAST_ERROR.swap(0, Ordering::Relaxed) {
            0 => Ok(()),
            code => Err(PlatformError::Command(format!("X error {code}"))),
        }
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        unsafe { (self.x.close)(self.dpy) };
    }
}

pub fn has_extension(name: &str) -> Result<bool> {
    let c = Conn::open()?;
    let name = CString::new(name).map_err(|_| PlatformError::Command("extension name has a NUL".into()))?;
    let (mut opcode, mut event, mut error) = (0, 0, 0);
    Ok(unsafe { (c.x.query_extension)(c.dpy, name.as_ptr(), &mut opcode, &mut event, &mut error) } != 0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Acceleration {
    pub render_node: Option<PathBuf>,
    pub dri3: bool,
}

impl Acceleration {
    pub fn available(&self) -> bool {
        self.render_node.is_some() && self.dri3
    }
}

pub fn acceleration() -> Acceleration {
    Acceleration { render_node: render_node(Path::new("/dev/dri")), dri3: has_extension("DRI3").unwrap_or(false) }
}

pub fn render_node(dir: &Path) -> Option<PathBuf> {
    let mut nodes: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("renderD"))
        .map(|e| e.path())
        .collect();
    nodes.sort();
    nodes.into_iter().find(|p| std::fs::OpenOptions::new().read(true).write(true).open(p).is_ok())
}

pub fn screen() -> Result<Screen> {
    Ok(Conn::open()?.screen())
}

pub fn watch_screen(on_change: &mut dyn FnMut()) -> Result<()> {
    let c = Conn::open()?;
    let rr = c.x.rr.as_ref().ok_or(PlatformError::Unsupported("RandR (libXrandr.so.2 not found)"))?;
    let (mut event_base, mut error_base) = (0, 0);
    if unsafe { (rr.query_extension)(c.dpy, &mut event_base, &mut error_base) } == 0 {
        return Err(PlatformError::Unsupported("RandR on this X server"));
    }
    unsafe {
        (rr.select_input)(
            c.dpy,
            c.root,
            RR_SCREEN_CHANGE_NOTIFY_MASK | RR_CRTC_CHANGE_NOTIFY_MASK | RR_OUTPUT_CHANGE_NOTIFY_MASK,
        )
    };
    c.sync()?;
    let mut event: XEvent = [0; 24];
    loop {
        unsafe { (c.x.next_event)(c.dpy, &mut event) };
        let kind = unsafe { *event.as_ptr().cast::<c_int>() };
        if kind == event_base || kind == event_base + 1 {
            unsafe { (rr.update_configuration)(&mut event) };
            on_change();
        }
    }
}

fn pixel(r: u8, g: u8, b: u8, masks: [c_ulong; 3]) -> u32 {
    let channel = |v: u8, mask: c_ulong| -> u32 {
        let mask = mask as u32;
        if mask == 0 {
            return 0;
        }
        let shift = mask.trailing_zeros();
        let max = mask >> shift;
        ((u32::from(v) * max + 127) / 255) << shift
    };
    channel(r, masks[0]) | channel(g, masks[1]) | channel(b, masks[2])
}

#[derive(Debug, Clone, Copy)]
struct Layout {
    width: usize,
    height: usize,
    bits_per_pixel: usize,
    stride: usize,
    lsb_first: bool,
    masks: [c_ulong; 3],
}

fn pack(rgba: &[u8], l: Layout, out: &mut [u8]) -> bool {
    let bytes = match l.bits_per_pixel {
        16 => 2,
        24 => 3,
        32 => 4,
        _ => return false,
    };
    let (width, height, stride) = (l.width, l.height, l.stride);
    if stride < width * bytes || out.len() < stride * height || rgba.len() < width * height * 4 {
        return false;
    }
    for y in 0..height {
        let src = &rgba[y * width * 4..(y + 1) * width * 4];
        let dst = &mut out[y * stride..y * stride + width * bytes];
        for (p, d) in src.as_chunks::<4>().0.iter().zip(dst.chunks_exact_mut(bytes)) {
            let v = pixel(p[0], p[1], p[2], l.masks);
            let le = v.to_le_bytes();
            if l.lsb_first {
                d.copy_from_slice(&le[..bytes]);
            } else {
                for (i, byte) in d.iter_mut().enumerate() {
                    *byte = le[bytes - 1 - i];
                }
            }
        }
    }
    true
}

pub fn set_root_image(width: u32, height: u32, rgba: &[u8]) -> Result<()> {
    if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
        return Err(PlatformError::Command(format!("wallpaper buffer doesn't match {width}x{height}")));
    }
    let c = Conn::open()?;
    let x = c.x;
    let depth = unsafe { (x.default_depth)(c.dpy, c.screen) };
    let visual = unsafe { (x.default_visual)(c.dpy, c.screen) };
    let image =
        unsafe { (x.create_image)(c.dpy, visual, depth as c_uint, ZPIXMAP, 0, ptr::null_mut(), width, height, 32, 0) };
    if image.is_null() {
        return Err(PlatformError::Command("XCreateImage failed".into()));
    }
    let (stride, bpp, masks) = unsafe {
        (
            (*image).bytes_per_line as usize,
            (*image).bits_per_pixel as usize,
            [(*image).red_mask, (*image).green_mask, (*image).blue_mask],
        )
    };
    let size = stride * height as usize;
    let data = unsafe { libc::malloc(size) }.cast::<u8>();
    if data.is_null() {
        unsafe { (x.destroy_image)(image) };
        return Err(PlatformError::Command("out of memory for the wallpaper".into()));
    }
    unsafe {
        (*image).data = data.cast();
        (*image).byte_order = if cfg!(target_endian = "little") { LSB_FIRST } else { 1 };
    }
    let out = unsafe { std::slice::from_raw_parts_mut(data, size) };
    let layout = Layout {
        width: width as usize,
        height: height as usize,
        bits_per_pixel: bpp,
        stride,
        lsb_first: cfg!(target_endian = "little"),
        masks,
    };
    if !pack(rgba, layout, out) {
        unsafe { (x.destroy_image)(image) };
        return Err(PlatformError::Command(format!("unsupported X visual: depth {depth}, {bpp} bits per pixel")));
    }

    let pixmap = unsafe { (x.create_pixmap)(c.dpy, c.root, width, height, depth as c_uint) };
    let gc = unsafe { (x.create_gc)(c.dpy, pixmap, 0, ptr::null_mut()) };
    unsafe {
        (x.put_image)(c.dpy, pixmap, gc, image, 0, 0, 0, 0, width, height);
        (x.free_gc)(c.dpy, gc);
        (x.destroy_image)(image);
    }
    if let Err(e) = c.sync() {
        return Err(PlatformError::Command(format!("drawing the wallpaper: {e}")));
    }

    let (xroot, esetroot) = (c.atom(c"_XROOTPMAP_ID"), c.atom(c"ESETROOT_PMAP_ID"));
    let pixmap_of =
        |atom| c.longs(c.root, atom).filter(|(kind, _)| *kind == XA_PIXMAP).and_then(|(_, v)| v.first().copied());
    if let (Some(old), Some(old_e)) = (pixmap_of(xroot), pixmap_of(esetroot))
        && old == old_e
        && old != pixmap
    {
        unsafe { (x.kill_client)(c.dpy, old) };
    }
    let value: c_ulong = pixmap;
    unsafe {
        for atom in [xroot, esetroot] {
            (x.change_property)(c.dpy, c.root, atom, XA_PIXMAP, 32, PROP_MODE_REPLACE, (&raw const value).cast(), 1);
        }
        (x.set_background_pixmap)(c.dpy, c.root, pixmap);
        (x.clear_window)(c.dpy, c.root);
    }
    let _ = c.sync();
    unsafe { (x.set_close_down_mode)(c.dpy, RETAIN_PERMANENT) };
    Ok(())
}

#[allow(clippy::useless_conversion)]
fn wide(v: c_ulong) -> u64 {
    u64::from(v)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientWindow {
    pub id: u64,
    pub instance: String,
    pub class: String,
    pub window_type: Vec<String>,
    pub override_redirect: bool,
    pub viewable: bool,
    pub geometry: Geometry,
    pub strut: Option<Vec<u64>>,
}

pub fn client_windows() -> Result<Vec<ClientWindow>> {
    let c = Conn::open()?;
    let x = c.x;
    let (mut root, mut parent, mut children, mut n) = (0, 0, ptr::null_mut(), 0);
    if unsafe { (x.query_tree)(c.dpy, c.root, &mut root, &mut parent, &mut children, &mut n) } == 0 {
        return Err(PlatformError::Command("XQueryTree failed".into()));
    }
    let ids: Vec<Window> = if children.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(children, n as usize) }.to_vec()
    };
    if !children.is_null() {
        unsafe { (x.free)(children.cast()) };
    }
    let (wm_type, strut) = (c.atom(c"_NET_WM_WINDOW_TYPE"), c.atom(c"_NET_WM_STRUT_PARTIAL"));
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let mut attrs: XWindowAttributes = unsafe { mem::zeroed() };
        if unsafe { (x.window_attributes)(c.dpy, id, &mut attrs) } == 0 {
            continue;
        }
        let mut hint = XClassHint { res_name: ptr::null_mut(), res_class: ptr::null_mut() };
        let (mut instance, mut class) = (String::new(), String::new());
        if unsafe { (x.class_hint)(c.dpy, id, &mut hint) } != 0 {
            for (p, s) in [(hint.res_name, &mut instance), (hint.res_class, &mut class)] {
                if !p.is_null() {
                    *s = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
                    unsafe { (x.free)(p.cast()) };
                }
            }
        }
        let window_type = c
            .longs(id, wm_type)
            .filter(|(kind, _)| *kind == XA_ATOM)
            .map(|(_, atoms)| atoms.into_iter().map(|a| c.atom_name(a)).collect())
            .unwrap_or_default();
        let strut = c
            .longs(id, strut)
            .filter(|(kind, v)| *kind == XA_CARDINAL && v.len() == 12)
            .map(|(_, v)| v.into_iter().map(wide).collect());
        out.push(ClientWindow {
            id: wide(id),
            instance,
            class,
            window_type,
            override_redirect: attrs.override_redirect != 0,
            viewable: attrs.map_state == IS_VIEWABLE,
            geometry: Geometry {
                x: attrs.x,
                y: attrs.y,
                width: attrs.width.max(0) as u32,
                height: attrs.height.max(0) as u32,
            },
            strut,
        });
    }
    LAST_ERROR.store(0, Ordering::Relaxed);
    Ok(out)
}

pub fn root_pixmap() -> Result<Option<u64>> {
    let c = Conn::open()?;
    let atom = c.atom(c"_XROOTPMAP_ID");
    Ok(c.longs(c.root, atom).filter(|(kind, _)| *kind == XA_PIXMAP).and_then(|(_, v)| v.first().map(|&p| wide(p))))
}

struct Idle {
    conn: Conn,
    info: *mut ScreenSaverInfo,
}

unsafe impl Send for Idle {}

static IDLE: LazyLock<Option<Mutex<Idle>>> = LazyLock::new(|| {
    let conn = Conn::open().ok()?;
    let xss = conn.x.xss.as_ref()?;
    let info = unsafe { (xss.alloc)() };
    (!info.is_null()).then(|| Mutex::new(Idle { conn, info }))
});

pub fn idle_time() -> Option<Duration> {
    let idle = IDLE.as_ref()?.lock().unwrap_or_else(|e| e.into_inner());
    let xss = idle.conn.x.xss.as_ref()?;
    let ok = unsafe { (xss.query)(idle.conn.dpy, idle.conn.root, idle.info) } != 0;
    ok.then(|| Duration::from_millis(unsafe { (*idle.info).idle }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RGB888: [c_ulong; 3] = [0xff0000, 0x00ff00, 0x0000ff];
    const RGB565: [c_ulong; 3] = [0xf800, 0x07e0, 0x001f];

    #[test]
    fn packs_truecolor_pixels_in_server_byte_order() {
        let layout = |width, bits_per_pixel, stride, lsb_first, masks| Layout {
            width,
            height: 1,
            bits_per_pixel,
            stride,
            lsb_first,
            masks,
        };
        let rgba = [0x12, 0x34, 0x56, 0xff, 0xff, 0xff, 0xff, 0xff];
        let mut out = vec![0u8; 16];
        assert!(pack(&rgba, layout(2, 32, 16, true, RGB888), &mut out));
        assert_eq!(&out[..8], &[0x56, 0x34, 0x12, 0, 0xff, 0xff, 0xff, 0]);
        assert!(pack(&rgba, layout(2, 32, 16, false, RGB888), &mut out));
        assert_eq!(&out[..4], &[0, 0x12, 0x34, 0x56]);
        assert!(pack(&rgba, layout(2, 24, 6, true, RGB888), &mut out));
        assert_eq!(&out[..6], &[0x56, 0x34, 0x12, 0xff, 0xff, 0xff]);

        let mut out = vec![0u8; 4];
        assert!(pack(&rgba[4..], layout(1, 16, 4, true, RGB565), &mut out));
        assert_eq!(&out[..2], &[0xff, 0xff]);
        assert_eq!(pixel(0xff, 0, 0, RGB565), 0xf800);
        assert_eq!(pixel(0x80, 0x80, 0x80, RGB565), (16 << 11) | (32 << 5) | 16);
    }

    #[test]
    fn rejects_unknown_layouts_and_short_buffers() {
        let layout = |width, bits_per_pixel, stride| Layout {
            width,
            height: 1,
            bits_per_pixel,
            stride,
            lsb_first: true,
            masks: RGB888,
        };
        let rgba = [0u8; 4];
        let mut out = vec![0u8; 8];
        assert!(!pack(&rgba, layout(1, 8, 8), &mut out));
        assert!(!pack(&rgba, layout(2, 32, 8), &mut out), "rgba shorter than the image");
        assert!(!pack(&rgba, layout(1, 32, 2), &mut out), "stride shorter than a row");
    }

    #[test]
    fn render_nodes_must_exist_and_open() {
        let dir = std::env::temp_dir().join(format!("mojave-dri-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(render_node(&dir), None);
        std::fs::write(dir.join("card0"), b"").unwrap();
        assert_eq!(render_node(&dir), None, "a card node alone isn't a render node");
        std::fs::write(dir.join("renderD129"), b"").unwrap();
        std::fs::write(dir.join("renderD128"), b"").unwrap();
        assert_eq!(render_node(&dir), Some(dir.join("renderD128")));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(render_node(&dir), None);
        let none = Acceleration { render_node: None, dri3: true };
        assert!(!none.available());
        assert!(Acceleration { render_node: Some("/dev/dri/renderD128".into()), dri3: true }.available());
    }

    #[test]
    #[ignore]
    fn sets_the_root_background_on_a_live_server() {
        let screen = screen().unwrap();
        assert!(!screen.monitors.is_empty());
        let (w, h) = (screen.width, screen.height);
        let rgba: Vec<u8> = (0..w * h).flat_map(|_| [0x20, 0x40, 0x60, 0xff]).collect();
        set_root_image(w, h, &rgba).unwrap();
        let first = root_pixmap().unwrap().expect("_XROOTPMAP_ID set");
        set_root_image(w, h, &rgba).unwrap();
        let second = root_pixmap().unwrap().expect("_XROOTPMAP_ID set");
        assert_ne!(first, second, "a new pixmap replaces the old one");
        assert!(client_windows().is_ok());
    }
}
