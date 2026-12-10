use std::ffi::{c_uint, c_ulong, c_void};
use std::ptr;
use std::sync::atomic::Ordering;

use super::{
    Atom, Conn, LAST_ERROR, LSB_FIRST, Layout, PROP_MODE_REPLACE, RETAIN_PERMANENT, ShmSegmentInfo, XA_PIXMAP, XImage,
    ZPIXMAP, pack_rect,
};
use crate::{Damage, PlatformError, Result, RootCanvas, merge_damage};

const SHM_ENV: &str = "MOJAVE_X11_SHM";

struct Buffer {
    image: *mut XImage,
    shm: Option<Box<ShmSegmentInfo>>,
    data: *mut u8,
    size: usize,
}

struct Surface {
    width: u32,
    height: u32,
    pixmap: c_ulong,
    buffer: Buffer,
    layout: Layout,
}

pub struct Canvas {
    conn: Conn,
    gc: *mut c_void,
    surface: Option<Surface>,
    xroot: Atom,
    esetroot: Atom,
    compositor: Atom,
    adopted: bool,
    use_shm: bool,
}

unsafe impl Send for Canvas {}

pub fn canvas() -> Result<Box<dyn RootCanvas>> {
    let conn = Conn::open()?;
    let use_shm = std::env::var_os(SHM_ENV).is_none_or(|v| v != "0")
        && conn.x.shm.as_ref().is_some_and(|shm| unsafe { (shm.query)(conn.dpy) } != 0);
    let (xroot, esetroot) = (conn.atom(c"_XROOTPMAP_ID"), conn.atom(c"ESETROOT_PMAP_ID"));
    let manager = std::ffi::CString::new(format!("_NET_WM_CM_S{}", conn.screen)).expect("no NUL in an atom name");
    let compositor = conn.atom(&manager);
    Ok(Box::new(Canvas {
        conn,
        gc: ptr::null_mut(),
        surface: None,
        xroot,
        esetroot,
        compositor,
        adopted: false,
        use_shm,
    }))
}

fn x_failure(what: &str, error: PlatformError) -> PlatformError {
    let detail = match &error {
        PlatformError::Command(m) if m == "X error 11" => "the X server is out of memory (BadAlloc)".to_owned(),
        other => other.to_string(),
    };
    PlatformError::Command(format!("{what}: {detail}"))
}

impl Canvas {
    fn visual_depth(&self) -> (*mut c_void, c_uint) {
        let c = &self.conn;
        unsafe { ((c.x.default_visual)(c.dpy, c.screen), (c.x.default_depth)(c.dpy, c.screen) as c_uint) }
    }

    fn shm_buffer(&self, width: u32, height: u32) -> Option<Buffer> {
        let c = &self.conn;
        let shm = c.x.shm.as_ref().filter(|_| self.use_shm)?;
        let (visual, depth) = self.visual_depth();
        let mut info = Box::new(ShmSegmentInfo { shmseg: 0, shmid: -1, shmaddr: ptr::null_mut(), read_only: 0 });
        unsafe {
            let image = (shm.create_image)(c.dpy, visual, depth, ZPIXMAP, ptr::null_mut(), &mut *info, width, height);
            if image.is_null() {
                return None;
            }
            let size = (*image).bytes_per_line as usize * height as usize;
            let id = libc::shmget(libc::IPC_PRIVATE, size, libc::IPC_CREAT | 0o600);
            if id < 0 {
                (*image).data = ptr::null_mut();
                (c.x.destroy_image)(image);
                return None;
            }
            let addr = libc::shmat(id, ptr::null(), 0);
            if addr as isize == -1 {
                libc::shmctl(id, libc::IPC_RMID, ptr::null_mut());
                (*image).data = ptr::null_mut();
                (c.x.destroy_image)(image);
                return None;
            }
            info.shmid = id;
            info.shmaddr = addr.cast();
            info.read_only = 0;
            (*image).data = addr.cast();
            LAST_ERROR.store(0, Ordering::Relaxed);
            let attached = (shm.attach)(c.dpy, &mut *info) != 0;
            let failed = c.sync().is_err();
            libc::shmctl(id, libc::IPC_RMID, ptr::null_mut());
            if !attached || failed {
                libc::shmdt(addr);
                (*image).data = ptr::null_mut();
                (c.x.destroy_image)(image);
                return None;
            }
            ptr::write_bytes(addr.cast::<u8>(), 0, size);
            Some(Buffer { image, shm: Some(info), data: addr.cast(), size })
        }
    }

    fn plain_buffer(&self, width: u32, height: u32) -> Result<Buffer> {
        let c = &self.conn;
        let (visual, depth) = self.visual_depth();
        unsafe {
            let image = (c.x.create_image)(c.dpy, visual, depth, ZPIXMAP, 0, ptr::null_mut(), width, height, 32, 0);
            if image.is_null() {
                return Err(PlatformError::Command("XCreateImage failed".into()));
            }
            let size = (*image).bytes_per_line as usize * height as usize;
            let data = libc::calloc(1, size).cast::<u8>();
            if data.is_null() {
                (c.x.destroy_image)(image);
                return Err(PlatformError::Command("out of memory for the wallpaper".into()));
            }
            (*image).data = data.cast();
            Ok(Buffer { image, shm: None, data, size })
        }
    }

    fn release_buffer(&self, buffer: Buffer) {
        let c = &self.conn;
        unsafe {
            if let Some(mut info) = buffer.shm {
                if let Some(shm) = &c.x.shm {
                    (shm.detach)(c.dpy, &mut *info);
                }
                let _ = c.sync();
                libc::shmdt(info.shmaddr.cast());
                (*buffer.image).data = ptr::null_mut();
            }
            (c.x.destroy_image)(buffer.image);
        }
    }

    fn create_surface(&mut self, width: u32, height: u32) -> Result<Surface> {
        let (_, depth) = self.visual_depth();
        let c = &self.conn;
        let pixmap = unsafe { (c.x.create_pixmap)(c.dpy, c.root, width, height, depth) };
        c.sync().map_err(|e| x_failure(&format!("allocating a {width}x{height} background pixmap"), e))?;
        if self.gc.is_null() {
            self.gc = unsafe { (c.x.create_gc)(c.dpy, pixmap, 0, ptr::null_mut()) };
        }
        let free_pixmap = |canvas: &Canvas| unsafe { (canvas.conn.x.free_pixmap)(canvas.conn.dpy, pixmap) };
        let buffer = match self.shm_buffer(width, height) {
            Some(b) => b,
            None => match self.plain_buffer(width, height) {
                Ok(b) => b,
                Err(e) => {
                    free_pixmap(self);
                    return Err(e);
                }
            },
        };
        let image = buffer.image;
        let layout = unsafe {
            Layout {
                width: width as usize,
                height: height as usize,
                bits_per_pixel: (*image).bits_per_pixel as usize,
                stride: (*image).bytes_per_line as usize,
                lsb_first: (*image).byte_order == LSB_FIRST,
                masks: [(*image).red_mask, (*image).green_mask, (*image).blue_mask],
            }
        };
        if !matches!(layout.bits_per_pixel, 16 | 24 | 32) || layout.masks.contains(&0) {
            let bpp = layout.bits_per_pixel;
            self.release_buffer(buffer);
            free_pixmap(self);
            return Err(PlatformError::Command(format!("unsupported X visual: depth {depth}, {bpp} bits per pixel")));
        }
        Ok(Surface { width, height, pixmap, buffer, layout })
    }

    fn destroy_surface(&self, surface: Surface) {
        self.release_buffer(surface.buffer);
        unsafe { (self.conn.x.free_pixmap)(self.conn.dpy, surface.pixmap) };
    }

    fn install(&mut self, pixmap: c_ulong) {
        let c = &self.conn;
        let x = c.x;
        let pixmap_of =
            |atom| c.longs(c.root, atom).filter(|(kind, _)| *kind == XA_PIXMAP).and_then(|(_, v)| v.first().copied());
        if !self.adopted {
            if let (Some(old), Some(old_e)) = (pixmap_of(self.xroot), pixmap_of(self.esetroot))
                && old == old_e
                && old != pixmap
            {
                unsafe { (x.kill_client)(c.dpy, old) };
            }
            unsafe { (x.set_close_down_mode)(c.dpy, RETAIN_PERMANENT) };
            self.adopted = true;
        }
        self.publish(pixmap);
        unsafe {
            (x.set_background_pixmap)(c.dpy, c.root, pixmap);
            (x.clear_window)(c.dpy, c.root);
        }
    }

    fn compositing(&self) -> bool {
        let c = &self.conn;
        unsafe { (c.x.selection_owner)(c.dpy, self.compositor) != 0 }
    }

    fn publish(&self, pixmap: c_ulong) {
        let c = &self.conn;
        for atom in [self.xroot, self.esetroot] {
            unsafe {
                (c.x.change_property)(
                    c.dpy,
                    c.root,
                    atom,
                    XA_PIXMAP,
                    32,
                    PROP_MODE_REPLACE,
                    (&raw const pixmap).cast(),
                    1,
                );
            }
        }
    }

    fn draw(&self, surface: &Surface, rgba: &[u8], rects: &[Damage]) -> Result<()> {
        let c = &self.conn;
        let out = unsafe { std::slice::from_raw_parts_mut(surface.buffer.data, surface.buffer.size) };
        for r in rects {
            if !pack_rect(rgba, surface.layout, *r, out) {
                return Err(PlatformError::Command(format!(
                    "unsupported X visual: {} bits per pixel",
                    surface.layout.bits_per_pixel
                )));
            }
        }
        for r in rects {
            let (x, y) = (r.x as i32, r.y as i32);
            unsafe {
                match (&surface.buffer.shm, &c.x.shm) {
                    (Some(_), Some(shm)) => {
                        (shm.put_image)(
                            c.dpy,
                            surface.pixmap,
                            self.gc,
                            surface.buffer.image,
                            x,
                            y,
                            x,
                            y,
                            r.width,
                            r.height,
                            0,
                        );
                    }
                    _ => {
                        (c.x.put_image)(
                            c.dpy,
                            surface.pixmap,
                            self.gc,
                            surface.buffer.image,
                            x,
                            y,
                            x,
                            y,
                            r.width,
                            r.height,
                        );
                    }
                }
            }
        }
        Ok(())
    }
}

impl RootCanvas for Canvas {
    fn present(&mut self, width: u32, height: u32, rgba: &[u8], damage: &[Damage]) -> Result<()> {
        if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
            return Err(PlatformError::Command(format!("wallpaper buffer doesn't match {width}x{height}")));
        }
        let resized = self.surface.as_ref().is_none_or(|s| (s.width, s.height) != (width, height));
        if resized {
            let fresh = self.create_surface(width, height)?;
            let drawn = self
                .draw(&fresh, rgba, &[Damage::full(width, height)])
                .and_then(|()| self.conn.sync().map_err(|e| x_failure("drawing the wallpaper", e)));
            if let Err(e) = drawn {
                self.destroy_surface(fresh);
                return Err(e);
            }
            self.install(fresh.pixmap);
            if let Some(old) = self.surface.replace(fresh) {
                self.destroy_surface(old);
            }
        } else {
            let rects = merge_damage(damage, width, height);
            if rects.is_empty() {
                return Ok(());
            }
            let surface = self.surface.as_ref().expect("a surface exists when it was not just resized");
            self.draw(surface, rgba, &rects)?;
            let c = &self.conn;
            for r in &rects {
                unsafe { (c.x.clear_area)(c.dpy, c.root, r.x as i32, r.y as i32, r.width, r.height, 0) };
            }
            if self.compositing() {
                self.publish(surface.pixmap);
            }
        }
        self.conn.sync().map_err(|e| x_failure("drawing the wallpaper", e))
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        if let Some(surface) = self.surface.take() {
            self.release_buffer(surface.buffer);
        }
        if !self.gc.is_null() {
            unsafe { (self.conn.x.free_gc)(self.conn.dpy, self.gc) };
        }
    }
}
