use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use mojave_core::UiStyle;
use mojave_core::config::DEFAULT_UI_FONT;
use mojave_theme::{Appearance, Tokens};

use crate::ctx::Listeners;

const STYLE: &str = include_str!("style.css");
const FRAME: Duration = Duration::from_millis(33);

const UI_LAYERS: StyleLayers = &[
    (UiStyle::Classic, include_str!("styles/classic.css")),
    (UiStyle::Soft, include_str!("styles/soft.css")),
    (UiStyle::Console, include_str!("styles/console.css")),
];

const NO_COMPOSITOR: &str = include_str!("styles/no-compositor.css");
const NO_COMPOSITOR_CLASSIC: &str = "popover > contents, popover.menu > contents, popover.background > contents, tooltip, tooltip.background { box-shadow: inset 1px 1px @mj_bevel_hi, inset -1px -1px @mj_bevel_lo; }\n";
const NO_COMPOSITOR_SOFT: &str = "popover > contents, popover.menu > contents, popover.background > contents, tooltip, tooltip.background { border: 1px solid @mj_border_strong; }\n";

pub type StyleLayers = &'static [(UiStyle, &'static str)];

pub const STYLE_LAYER_PRIORITY: u32 = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1;

struct Inner {
    display: gdk::Display,
    palette: gtk::CssProvider,
    fonts: gtk::CssProvider,
    compositing: gtk::CssProvider,
    current: RefCell<Appearance>,
    last_css: RefCell<String>,
    anim: RefCell<Option<glib::SourceId>>,
    listeners: Listeners<Appearance>,
    style: Cell<UiStyle>,
    layers: RefCell<Vec<(gtk::CssProvider, StyleLayers)>>,
    style_listeners: Listeners<UiStyle>,
    font_args: RefCell<(String, String, f32)>,
}

#[derive(Clone)]
pub struct ThemeController(Rc<Inner>);

impl ThemeController {
    pub fn install(display: &gdk::Display, initial: Appearance) -> Self {
        let base = gtk::CssProvider::new();
        base.load_from_string(STYLE);
        let palette = gtk::CssProvider::new();
        let fonts = gtk::CssProvider::new();
        let compositing = gtk::CssProvider::new();
        let prio = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION;

        gtk::style_context_add_provider_for_display(display, &palette, prio);
        gtk::style_context_add_provider_for_display(display, &base, prio);
        gtk::style_context_add_provider_for_display(display, &fonts, STYLE_LAYER_PRIORITY + 1);
        gtk::style_context_add_provider_for_display(display, &compositing, STYLE_LAYER_PRIORITY + 1);
        let this = ThemeController(Rc::new(Inner {
            display: display.clone(),
            palette,
            fonts,
            compositing,
            current: RefCell::new(initial),
            last_css: RefCell::new(String::new()),
            anim: RefCell::new(None),
            listeners: RefCell::new(Vec::new()),
            style: Cell::new(UiStyle::Modern),
            layers: RefCell::new(Vec::new()),
            style_listeners: RefCell::new(Vec::new()),
            font_args: RefCell::new((DEFAULT_UI_FONT.into(), "Iosevka".into(), 10.0)),
        }));
        this.add_style_layers(UI_LAYERS);
        this.load_fonts();
        this.load_compositing();
        let weak = Rc::downgrade(&this.0);
        display.connect_notify_local(Some("composited"), move |_, _| {
            if let Some(inner) = weak.upgrade() {
                ThemeController(inner).load_compositing();
            }
        });
        this.apply(initial);
        this
    }

    pub fn style(&self) -> UiStyle {
        self.0.style.get()
    }

    pub fn add_style_layers(&self, layers: StyleLayers) {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(layer_css(layers, self.style()));
        gtk::style_context_add_provider_for_display(&self.0.display, &provider, STYLE_LAYER_PRIORITY);
        self.0.layers.borrow_mut().push((provider, layers));
    }

    pub fn set_style(&self, style: UiStyle) {
        if self.0.style.replace(style) == style {
            return;
        }
        for (provider, layers) in self.0.layers.borrow().iter() {
            provider.load_from_string(layer_css(layers, style));
        }
        self.load_fonts();
        self.load_compositing();
        crate::widgets::style_changed(style);
        let listeners: Vec<_> = self.0.style_listeners.borrow().clone();
        for l in listeners {
            l(&style);
        }
    }

    pub fn connect_style(&self, f: impl Fn(&UiStyle) + 'static) {
        self.0.style_listeners.borrow_mut().push(Rc::new(f));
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
        *self.0.font_args.borrow_mut() = (ui.into(), mono.into(), size_pt);
        self.load_fonts();
    }

    fn load_fonts(&self) {
        let (ui, mono, size_pt) = self.0.font_args.borrow().clone();
        let style = self.style();
        let q = |s: &str| s.replace(['"', '\\', ';', '}'], "");
        let ui = match style {
            UiStyle::Console => format!("\"{}\", \"Iosevka\", \"IBM Plex Mono\"", q(&mono)),
            _ if ui == DEFAULT_UI_FONT => format!("\"{}\"", style.ui_font()),
            _ => format!("\"{}\"", q(&ui)),
        };
        let css = format!(
            "window.mojave {{ font-family: {ui}, \"IBM Plex Sans\", \"Helvetica Neue\", \"DejaVu Sans\", sans-serif; font-size: {size:.1}pt; }}\n\
             .mj-mono, .mj-num, .mj-kbd, .mj-ws, .mj-badge {{ font-family: \"{mono}\", \"Iosevka\", \"Iosevka Term\", \"SF Mono\", Menlo, \"DejaVu Sans Mono\", monospace; }}\n",
            mono = q(&mono),
            size = size_pt.clamp(7.0, 16.0),
        );
        self.0.fonts.load_from_string(&css);
    }

    fn load_compositing(&self) {
        let tail = match self.style() {
            UiStyle::Classic => NO_COMPOSITOR_CLASSIC,
            UiStyle::Soft => NO_COMPOSITOR_SOFT,
            _ => "",
        };
        let css = if self.0.display.is_composited() { String::new() } else { format!("{NO_COMPOSITOR}{tail}") };
        self.0.compositing.load_from_string(&css);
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

fn layer_css(layers: StyleLayers, style: UiStyle) -> &'static str {
    layers.iter().find(|(s, _)| *s == style).map_or("", |(_, css)| css)
}
