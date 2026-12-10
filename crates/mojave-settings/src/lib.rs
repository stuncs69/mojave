mod appearance;
mod defaults;
mod displays;
mod form;
mod input;
mod keyboard;
mod pages;
mod startup;
mod system;

use std::cell::Cell;

use gtk::prelude::*;
use mojave_core::UiStyle;
use mojave_core::config::Config;
use mojave_ui::standalone::AppSpec;
use mojave_ui::theme::StyleLayers;
use mojave_ui::widgets;
use mojave_ui::{Ctx, Icon, IconView};

pub const APP: AppSpec =
    AppSpec { name: "mojave-settings", id: "org.mojave.Settings", title: "Settings", width: 880, height: 600 };

const CSS: &str = include_str!("style.css");
const LAYERS: StyleLayers = &[
    (UiStyle::Classic, include_str!("styles/classic.css")),
    (UiStyle::Soft, include_str!("styles/soft.css")),
    (UiStyle::Console, include_str!("styles/console.css")),
];

struct Page {
    id: &'static str,
    title: &'static str,
    icon: Icon,
    build: fn(&Ctx) -> gtk::Widget,
}

const PAGES: &[Page] = &[
    Page { id: "appearance", title: "Appearance", icon: Icon::Adaptive, build: appearance::page },
    Page { id: "tiling", title: "Tiling", icon: Icon::Tiles, build: pages::tiling },
    Page { id: "statusbar", title: "Statusbar", icon: Icon::Clock, build: pages::statusbar },
    Page { id: "notifications", title: "Notifications", icon: Icon::Bell, build: pages::notifications },
    Page { id: "keyboard", title: "Keyboard", icon: Icon::Keyboard, build: keyboard::page },
    Page { id: "input", title: "Mouse & touchpad", icon: Icon::Sliders, build: input::page },
    Page { id: "displays", title: "Displays", icon: Icon::Display, build: displays::page },
    Page { id: "power", title: "Power", icon: Icon::Power, build: pages::power },
    Page { id: "launcher", title: "Launcher", icon: Icon::Search, build: pages::launcher },
    Page { id: "startup", title: "Startup apps", icon: Icon::Apps, build: startup::page },
    Page { id: "defaults", title: "Default apps", icon: Icon::Check, build: defaults::page },
    Page { id: "system", title: "System", icon: Icon::Info, build: system::page },
];

pub fn page_ids() -> impl Iterator<Item = &'static str> {
    PAGES.iter().map(|p| p.id)
}

fn install_css(ctx: &Ctx) {
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    if DONE.replace(true) {
        return;
    }
    let Some(display) = gtk::gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    ctx.theme.add_style_layers(LAYERS);
}

fn transition_ms(cfg: &Config) -> u32 {
    let style = cfg.appearance.style;
    match (cfg.appearance.animations && style.metrics().motion, style) {
        (false, _) => 0,
        (true, UiStyle::Soft) => 180,
        (true, _) => 120,
    }
}

const SAVE_HINT: &str = "Changes save as you make them";
const KEY_HINT: &str = "↑↓ section  tab move  space toggle";

pub fn build(ctx: &Ctx) -> gtk::Widget {
    build_at(ctx, None)
}

pub fn build_at(ctx: &Ctx, page: Option<&str>) -> gtk::Widget {
    install_css(ctx);
    let root = widgets::vbox(0);
    root.add_css_class("mj-settings");
    root.set_hexpand(true);
    root.set_vexpand(true);

    let bar = widgets::toolbar();
    bar.append(&IconView::decorative(Icon::Gear, 14).widget);
    let title = widgets::label(PAGES[0].title, &["mj-heading"]);
    bar.append(&title);
    bar.append(&widgets::spacer());
    let hint = widgets::label(SAVE_HINT, &["mj-faint", "mj-caption"]);
    widgets::follow_style(&hint, |h, s| h.set_text(if s == UiStyle::Console { KEY_HINT } else { SAVE_HINT }));
    hint.set_ellipsize(gtk::pango::EllipsizeMode::End);
    bar.append(&hint);
    root.append(&bar);

    let body = widgets::hbox(0);
    body.set_vexpand(true);
    let nav =
        gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Browse).css_classes(["mj-settings-nav"]).build();
    nav.update_property(&[gtk::accessible::Property::Label("Settings sections")]);
    let side = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .width_request(148)
        .child(&nav)
        .css_classes(["mj-sidebar"])
        .build();
    body.append(&side);

    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(transition_ms(&ctx.config.get()))
        .hexpand(true)
        .vexpand(true)
        .build();
    for p in PAGES {
        let row = widgets::hbox(8);
        row.append(&IconView::decorative(p.icon, 14).widget);
        row.append(&widgets::label(p.title, &[]));
        let r = gtk::ListBoxRow::builder().child(&row).build();
        r.update_property(&[gtk::accessible::Property::Label(p.title)]);
        nav.append(&r);
        stack.add_named(&(p.build)(ctx), Some(p.id));
    }
    body.append(&stack);
    root.append(&body);

    let (s, t) = (stack.clone(), title.clone());
    nav.connect_row_selected(move |_, row| {
        if let Some(p) = row.and_then(|r| PAGES.get(r.index().max(0) as usize)) {
            s.set_visible_child_name(p.id);
            t.set_text(p.title);
        }
    });
    form::on_config(ctx, &stack, |s, cfg| s.set_transition_duration(transition_ms(cfg)));

    let start = page.and_then(|id| PAGES.iter().position(|p| p.id == id)).unwrap_or(0);
    nav.select_row(nav.row_at_index(start as i32).as_ref());
    root.upcast()
}
