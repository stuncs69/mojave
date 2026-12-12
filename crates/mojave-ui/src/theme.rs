use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use mojave_core::UiStyle;
use mojave_core::config::DEFAULT_UI_FONT;
use mojave_theme::{Appearance, Tokens};

use crate::css::{self, SHARED, Sheet};
use crate::ctx::Listeners;

const FRAME: Duration = Duration::from_millis(33);

pub type StyleLayers = &'static [(UiStyle, &'static str)];

pub const STYLE_LAYER_PRIORITY: u32 = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1;

struct Inner {
    display: gdk::Display,
    palette: gtk::CssProvider,
    shared: gtk::CssProvider,
    fonts: gtk::CssProvider,
    compositing: gtk::CssProvider,
    translucency: gtk::CssProvider,
    background_alpha: Cell<f32>,
    current: RefCell<Appearance>,
    last_css: RefCell<String>,
    anim: RefCell<Option<glib::SourceId>>,
    listeners: Listeners<Appearance>,
    style: Cell<UiStyle>,
    animations: Cell<bool>,
    sheets: RefCell<Vec<(gtk::CssProvider, Sheet)>>,
    style_listeners: Listeners<UiStyle>,
    font_args: RefCell<(String, String, f32)>,
}

#[derive(Clone)]
pub struct ThemeController(Rc<Inner>);

impl ThemeController {
    pub fn install(display: &gdk::Display, initial: Appearance) -> Self {
        let palette = gtk::CssProvider::new();
        let shared = gtk::CssProvider::new();
        let fonts = gtk::CssProvider::new();
        let compositing = gtk::CssProvider::new();
        let translucency = gtk::CssProvider::new();
        let prio = gtk::STYLE_PROVIDER_PRIORITY_APPLICATION;

        gtk::style_context_add_provider_for_display(display, &palette, prio);
        gtk::style_context_add_provider_for_display(display, &shared, prio);
        gtk::style_context_add_provider_for_display(display, &fonts, STYLE_LAYER_PRIORITY + 1);
        gtk::style_context_add_provider_for_display(display, &compositing, STYLE_LAYER_PRIORITY + 1);
        gtk::style_context_add_provider_for_display(display, &translucency, STYLE_LAYER_PRIORITY + 1);
        let this = ThemeController(Rc::new(Inner {
            display: display.clone(),
            palette,
            shared,
            fonts,
            compositing,
            translucency,
            background_alpha: Cell::new(1.0),
            current: RefCell::new(initial),
            last_css: RefCell::new(String::new()),
            anim: RefCell::new(None),
            listeners: RefCell::new(Vec::new()),
            style: Cell::new(UiStyle::Modern),
            animations: Cell::new(true),
            sheets: RefCell::new(Vec::new()),
            style_listeners: RefCell::new(Vec::new()),
            font_args: RefCell::new((DEFAULT_UI_FONT.into(), "Iosevka".into(), 10.0)),
        }));
        this.load_shared();
        this.load_fonts();
        this.load_compositing();
        crate::widgets::motion_changed(UiStyle::Modern, true);
        let weak = Rc::downgrade(&this.0);
        display.connect_notify_local(Some("composited"), move |_, _| {
            if let Some(inner) = weak.upgrade() {
                let this = ThemeController(inner);
                this.load_compositing();
                this.load_translucency();
            }
        });
        this.apply(initial);
        this
    }

    pub fn style(&self) -> UiStyle {
        self.0.style.get()
    }

    pub fn animations(&self) -> bool {
        self.0.animations.get()
    }

    pub fn fast_ms(&self) -> u32 {
        self.style().metrics().fast_ms(self.animations())
    }

    pub fn reveal_ms(&self) -> u32 {
        self.style().metrics().reveal_ms(self.animations())
    }

    pub fn add_sheet(&self, sheet: Sheet) {
        if self.0.sheets.borrow().iter().any(|(_, s)| s.name == sheet.name) {
            return;
        }
        let provider = gtk::CssProvider::new();
        provider.load_from_string(&sheet.css(self.style(), self.animations()));
        gtk::style_context_add_provider_for_display(&self.0.display, &provider, STYLE_LAYER_PRIORITY);
        self.0.sheets.borrow_mut().push((provider, sheet));
    }

    pub fn add_style_layers(&self, layers: StyleLayers) {
        let provider = gtk::CssProvider::new();
        let sheet = Sheet { name: "", base: "", layers };
        provider.load_from_string(&sheet.css(self.style(), self.animations()));
        gtk::style_context_add_provider_for_display(&self.0.display, &provider, STYLE_LAYER_PRIORITY);
        self.0.sheets.borrow_mut().push((provider, sheet));
    }

    pub fn set_style(&self, style: UiStyle) {
        if self.0.style.replace(style) == style {
            return;
        }
        self.restyle();
        let listeners: Vec<_> = self.0.style_listeners.borrow().clone();
        for l in listeners {
            l(&style);
        }
    }

    pub fn set_animations(&self, animations: bool) {
        if self.0.animations.replace(animations) != animations {
            self.restyle();
        }
    }

    fn restyle(&self) {
        self.load_shared();
        let (style, animations) = (self.style(), self.animations());
        for (provider, sheet) in self.0.sheets.borrow().iter() {
            provider.load_from_string(&sheet.css(style, animations));
        }
        self.load_fonts();
        self.load_compositing();
        crate::widgets::motion_changed(style, animations);
    }

    fn load_shared(&self) {
        self.0.shared.load_from_string(&SHARED.css(self.style(), self.animations()));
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

    pub fn set_background_alpha(&self, alpha: f32) {
        if self.0.background_alpha.replace(alpha) != alpha {
            self.load_translucency();
        }
    }

    fn load_translucency(&self) {
        let css = css::translucency(self.0.background_alpha.get(), self.0.display.is_composited());
        self.0.translucency.load_from_string(&css);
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
        let css = if self.0.display.is_composited() {
            String::new()
        } else {
            css::expand(
                include_str!("styles/no-compositor.css"),
                &css::variables(&self.style().metrics(), self.animations()),
            )
        };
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

#[cfg(test)]
mod tests {
    use super::*;
    use mojave_core::phase::{Phase, Sun};

    fn controller() -> Option<ThemeController> {
        gtk::init().ok()?;
        let display = gdk::Display::default()?;
        let look = Appearance::fixed(Phase::Night, Sun { elevation: 0.5, progress: 0.5 });
        Some(ThemeController::install(&display, look))
    }

    #[test]
    fn switching_style_swaps_every_provider_and_notifies() {
        let Some(theme) = controller() else { return };
        const APP: Sheet = Sheet {
            name: "test-app",
            base: ".mj-test { min-height: $h_control; }",
            layers: &[(UiStyle::Console, ".mj-test { color: @mj_fg; }")],
        };
        theme.add_sheet(APP);
        theme.add_sheet(APP);
        assert_eq!(theme.0.sheets.borrow().len(), 1);

        let seen = Rc::new(RefCell::new(Vec::new()));
        let s = seen.clone();
        theme.connect_style(move |style| s.borrow_mut().push(*style));

        let parsed = |css: String| {
            let p = gtk::CssProvider::new();
            p.load_from_string(&css);
            p.to_str().to_string()
        };
        let shared = |t: &ThemeController| t.0.shared.to_str().to_string();
        let app = |t: &ThemeController| t.0.sheets.borrow()[0].0.to_str().to_string();
        let modern = (shared(&theme), app(&theme));
        assert_eq!(modern.0, parsed(SHARED.css(UiStyle::Modern, true)));
        assert_eq!(modern.1, parsed(APP.css(UiStyle::Modern, true)));

        theme.set_style(UiStyle::Console);
        assert_eq!(shared(&theme), parsed(SHARED.css(UiStyle::Console, true)));
        assert_eq!(app(&theme), parsed(APP.css(UiStyle::Console, true)));
        assert_ne!(shared(&theme), modern.0);
        assert_ne!(app(&theme), modern.1);

        theme.set_style(UiStyle::Console);
        theme.set_style(UiStyle::Soft);
        assert_eq!(shared(&theme), parsed(SHARED.css(UiStyle::Soft, true)));
        assert_eq!(*seen.borrow(), vec![UiStyle::Console, UiStyle::Soft]);

        theme.set_animations(false);
        assert_eq!(shared(&theme), parsed(SHARED.css(UiStyle::Soft, false)));
        assert_eq!((theme.fast_ms(), theme.reveal_ms()), (0, 0));
        assert_eq!(*seen.borrow(), vec![UiStyle::Console, UiStyle::Soft]);
        theme.set_animations(true);
        assert!(theme.fast_ms() > 0);
    }
}
