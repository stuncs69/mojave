use gtk::glib;
use gtk::prelude::*;
use mojave_core::config::{Config, RendererChoice};
use mojave_core::paths;
use mojave_core::window::{PANEL_GAP, WindowRole, centred, under_bar};

use crate::Ctx;
use crate::x11;

fn accelerated() -> bool {
    if cfg!(target_os = "macos") || std::env::var_os("DISPLAY").is_none() {
        return true;
    }
    mojave_platform::x11::acceleration().available()
}

pub fn init(program: &'static str) -> RendererChoice {
    glib::set_prgname(Some(program));
    let setting = Config::load(&paths::config_file()).map(|c| c.appearance.renderer).unwrap_or_default();
    let env = std::env::var("GSK_RENDERER").ok();
    let choice = setting.choose(env.as_deref(), accelerated);
    if let Some(name) = choice.gsk_renderer() {
        unsafe { std::env::set_var("GSK_RENDERER", name) };
    }
    choice
}

pub fn assign(window: &impl IsA<gtk::Window>, role: WindowRole, ctx: &Ctx) {
    let window = window.upcast_ref::<gtk::Window>();
    if matches!(role, WindowRole::Overlay | WindowRole::Panel) {
        window.set_decorated(false);
    }
    if role == WindowRole::App {
        window.add_css_class("mj-app");
    }
    let ctx = ctx.clone();
    window.connect_realize(move |w| {
        x11::set_role(w, role);
        let Some(monitor) = x11::primary_monitor(&WidgetExt::display(w)) else { return };
        let scale = monitor.scale_factor().max(1);
        let (width, height) = w.default_size();
        let size = ((width.max(1) * scale) as u32, (height.max(1) * scale) as u32);
        let area = x11::device_geometry(&monitor);
        match role {
            WindowRole::Overlay => x11::move_to(w, centred(area, size)),
            WindowRole::Panel | WindowRole::Notification => {
                let bar = ctx.config.get().bar.height + ctx.theme.style().metrics().bar_inset;
                let below = (bar + PANEL_GAP) * scale as u32;
                x11::move_to(w, under_bar(area, size, below, PANEL_GAP * scale as u32));
            }
            WindowRole::Dock | WindowRole::App | WindowRole::Cover => {}
        }
    });
}

pub fn show(window: &impl IsA<gtk::Window>, role: WindowRole) {
    let window = window.upcast_ref::<gtk::Window>();
    if role == WindowRole::Notification {
        window.set_visible(true);
    } else {
        window.present();
    }
}
