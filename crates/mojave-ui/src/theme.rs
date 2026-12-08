use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::gdk;
use gtk::glib;
use mojave_theme::{Appearance, Tokens};

use crate::ctx::Listeners;

const STYLE: &str = include_str!("style.css");
const FRAME: Duration = Duration::from_millis(33);

struct Inner {
    palette: gtk::CssProvider,
    fonts: gtk::CssProvider,
    current: RefCell<Appearance>,
    last_css: RefCell<String>,
    anim: RefCell<Option<glib::SourceId>>,
    listeners: Listeners<Appearance>,
}

#[derive(Clone)]
pub struct ThemeController(Rc<Inner>);

impl ThemeController {
    pub fn install(display: &gdk::Display, initial: Appearance) -> Self {
        let base = gtk::CssProvider::new();
        base.load_from_string(STYLE);
        let palette = gtk::CssProvider::new();
        let fonts = gtk::CssProvider::new();
        let prio = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION;

        gtk::style_context_add_provider_for_display(display, &palette, prio);
        gtk::style_context_add_provider_for_display(display, &base, prio);
        gtk::style_context_add_provider_for_display(display, &fonts, prio);
        let this = ThemeController(Rc::new(Inner {
            palette,
            fonts,
            current: RefCell::new(initial),
            last_css: RefCell::new(String::new()),
            anim: RefCell::new(None),
            listeners: RefCell::new(Vec::new()),
        }));
        this.set_fonts("IBM Plex Sans", "Iosevka", 10.0);
        this.apply(initial);
        this
    }

    pub fn appearance(&self) -> Appearance {
        *self.0.current.borrow()
    }

    pub fn tokens(&self) -> Tokens {
        self.appearance().tokens()
    }

    pub fn set(&self, look: Appearance) {
        self.cancel();
        self.apply(look);
    }

    pub fn track(&self, look: Appearance) {
        if self.0.anim.borrow().is_none() {
            self.apply(look);
        }
    }

    pub fn animate_to(&self, target: Appearance, duration: Duration) {
        self.cancel();
        if duration.is_zero() {
            self.apply(target);
            return;
        }
        let from = self.appearance();
        let start = Instant::now();
        let weak = Rc::downgrade(&self.0);
        let id = glib::timeout_add_local(FRAME, move || {
            let Some(inner) = weak.upgrade() else { return glib::ControlFlow::Break };
            let this = ThemeController(inner);
            let x = (start.elapsed().as_secs_f32() / duration.as_secs_f32()).min(1.0);
            let eased = if x < 0.5 { 4.0 * x * x * x } else { 1.0 - (-2.0 * x + 2.0).powi(3) / 2.0 };
            this.apply(from.blend(&target, eased));
            if x >= 1.0 {
                this.0.anim.borrow_mut().take();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
        *self.0.anim.borrow_mut() = Some(id);
    }

    pub fn is_animating(&self) -> bool {
        self.0.anim.borrow().is_some()
    }

    pub fn connect_changed(&self, f: impl Fn(&Appearance) + 'static) {
        self.0.listeners.borrow_mut().push(Rc::new(f));
    }

    pub fn set_fonts(&self, ui: &str, mono: &str, size_pt: f32) {
        let q = |s: &str| s.replace(['"', '\\', ';', '}'], "");
        let css = format!(
            "window.mojave {{ font-family: \"{ui}\", \"IBM Plex Sans\", \"Helvetica Neue\", \"DejaVu Sans\", sans-serif; font-size: {size:.1}pt; }}\n\
             .mj-mono, .mj-num, .mj-kbd, .mj-ws, .mj-badge {{ font-family: \"{mono}\", \"Iosevka\", \"Iosevka Term\", \"SF Mono\", Menlo, \"DejaVu Sans Mono\", monospace; }}\n",
            ui = q(ui),
            mono = q(mono),
            size = size_pt.clamp(7.0, 16.0),
        );
        self.0.fonts.load_from_string(&css);
    }

    fn cancel(&self) {
        if let Some(id) = self.0.anim.borrow_mut().take() {
            id.remove();
        }
    }

    fn apply(&self, look: Appearance) {
        if *self.0.current.borrow() == look && !self.0.last_css.borrow().is_empty() {
            return;
        }
        *self.0.current.borrow_mut() = look;
        let css = look.tokens().gtk_css();
        if *self.0.last_css.borrow() != css {
            self.0.palette.load_from_string(&css);
            *self.0.last_css.borrow_mut() = css;
        }

        let listeners: Vec<_> = self.0.listeners.borrow().clone();
        for l in listeners {
            l(&look);
        }
    }
}
