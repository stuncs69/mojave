use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use mojave_core::config::Config;
use mojave_ui::{Ctx, widgets};

pub fn on_config<W: IsA<glib::Object>>(ctx: &Ctx, w: &W, f: impl Fn(&W, &Config) + 'static) {
    let weak = w.downgrade();
    ctx.config.connect_changed(move |c| {
        if let Some(w) = weak.upgrade() {
            f(&w, c);
        }
    });
}

pub fn while_mapped(w: &impl IsA<gtk::Widget>, every: Duration, f: impl Fn() + 'static) {
    let f = Rc::new(f);
    let source: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    let s = source.clone();
    w.connect_map(move |_| {
        f();
        let f = f.clone();
        if let Some(old) = s.replace(Some(glib::timeout_add_local(every, move || {
            f();
            glib::ControlFlow::Continue
        }))) {
            old.remove();
        }
    });
    w.connect_unmap(move |_| {
        if let Some(id) = source.take() {
            id.remove();
        }
    });
}

pub fn spin(
    ctx: &Ctx,
    (min, max, step): (f64, f64, f64),
    digits: u32,
    get: impl Fn(&Config) -> f64 + 'static,
    set: impl Fn(&mut Config, f64) + 'static,
) -> gtk::SpinButton {
    let s = gtk::SpinButton::with_range(min, max, step);
    s.set_digits(digits);
    s.set_numeric(true);
    s.set_width_chars(if digits > 0 { 5 } else { 4 });
    s.set_max_width_chars(5);
    s.set_valign(gtk::Align::Center);
    s.set_value(get(&ctx.config.get()));
    let guard = Rc::new(Cell::new(false));
    let (c, g) = (ctx.clone(), guard.clone());
    s.connect_value_changed(move |s| {
        if !g.get() {
            let v = s.value();
            c.config.update(|cfg| set(cfg, v));
        }
    });
    on_config(ctx, &s, move |s, cfg| {
        guard.set(true);
        s.set_value(get(cfg));
        guard.set(false);
    });
    s
}

pub fn scale(
    ctx: &Ctx,
    (min, max, step): (f64, f64, f64),
    show: fn(f64) -> String,
    get: impl Fn(&Config) -> f64 + 'static,
    set: impl Fn(&mut Config, f64) + 'static,
) -> gtk::Box {
    let s = gtk::Scale::with_range(gtk::Orientation::Horizontal, min, max, step);
    s.set_draw_value(false);
    s.set_width_request(150);
    s.set_valign(gtk::Align::Center);
    let value = widgets::label("", &["mj-num", "mj-dim"]);
    value.set_width_chars(4);
    value.set_xalign(1.0);
    let v = value.clone();
    s.connect_value_changed(move |s| v.set_text(&show(s.value())));
    s.set_value(get(&ctx.config.get()));
    value.set_text(&show(s.value()));
    let guard = Rc::new(Cell::new(false));
    let (c, g) = (ctx.clone(), guard.clone());
    s.connect_value_changed(move |s| {
        if !g.get() {
            let v = s.value();
            c.config.update(|cfg| set(cfg, v));
        }
    });
    on_config(ctx, &s, move |s, cfg| {
        guard.set(true);
        s.set_value(get(cfg));
        guard.set(false);
    });
    let b = widgets::hstack(widgets::Gap::Md);
    b.append(&s);
    b.append(&value);
    b
}

pub fn switch(
    ctx: &Ctx,
    get: impl Fn(&Config) -> bool + 'static,
    set: impl Fn(&mut Config, bool) + 'static,
) -> widgets::Switch {
    let w = widgets::Switch::new();
    w.set_active(get(&ctx.config.get()));
    let guard = Rc::new(Cell::new(false));
    let (c, g) = (ctx.clone(), guard.clone());
    w.switch.connect_active_notify(move |s| {
        if !g.get() {
            let v = s.is_active();
            c.config.update(|cfg| set(cfg, v));
        }
    });
    on_config(ctx, &w.switch, move |s, cfg| {
        guard.set(true);
        s.set_active(get(cfg));
        guard.set(false);
    });
    w
}

pub fn text(
    ctx: &Ctx,
    width: i32,
    get: impl Fn(&Config) -> String + 'static,
    set: impl Fn(&mut Config, String) + 'static,
) -> gtk::Entry {
    let e = gtk::Entry::builder()
        .valign(gtk::Align::Center)
        .width_chars(width)
        .max_width_chars(width)
        .text(get(&ctx.config.get()))
        .build();
    let get = Rc::new(get);
    let commit = {
        let (c, get) = (ctx.clone(), get.clone());
        Rc::new(move |e: &gtk::Entry| {
            let v = e.text().trim().to_string();
            if v.is_empty() {
                e.set_text(&get(&c.config.get()));
            } else {
                c.config.update(|cfg| set(cfg, v));
            }
        })
    };
    let f = commit.clone();
    e.connect_activate(move |e| f(e));
    let focus = gtk::EventControllerFocus::new();
    let weak = e.downgrade();
    focus.connect_leave(move |_| {
        if let Some(e) = weak.upgrade() {
            commit(&e);
        }
    });
    e.add_controller(focus);
    on_config(ctx, &e, move |e, cfg| {
        let v = get(cfg);
        if e.text() != v {
            e.set_text(&v);
        }
    });
    e
}

pub fn row(title: &str, control: &impl IsA<gtk::Widget>, caption: &str) -> gtk::Box {
    let b = widgets::vstack(widgets::Gap::Xs);
    b.add_css_class("mj-row");
    let line = widgets::hstack(widgets::Gap::Xl);

    line.set_vexpand(true);
    b.set_vexpand(false);
    let l = widgets::label(title, &["mj-row-title"]);
    l.set_hexpand(true);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    line.append(&l);
    control.set_valign(gtk::Align::Center);
    line.append(control);
    b.append(&line);
    if !caption.is_empty() {
        b.append(&widgets::caption(caption));
    }
    b
}

pub fn page() -> (gtk::ScrolledWindow, gtk::Box) {
    let col = widgets::vbox(0);
    col.add_css_class("mj-page");
    let sw = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .hexpand(true)
        .vexpand(true)
        .child(&col)
        .build();
    (sw, col)
}

pub fn group(col: &gtk::Box, title: &str, rows: &[gtk::Box]) -> gtk::Box {
    col.append(&widgets::section(title));
    let card = widgets::vbox(0);
    card.add_css_class("mj-card");
    for r in rows {
        card.append(r);
    }
    col.append(&card);
    card
}
