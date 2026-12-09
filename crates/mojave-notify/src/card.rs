use gtk::pango::{EllipsizeMode, WrapMode};
use gtk::prelude::*;
use mojave_core::notify::{Notification, Urgency, relative_age};
use mojave_platform::clock::unix_now;
use mojave_ui::widgets::{hbox, label, spacer, vbox};
use mojave_ui::{Ctx, Icon, IconView};

pub(crate) struct Card {
    pub root: gtk::Box,
    pub age: gtk::Label,
}

pub fn card(ctx: &Ctx, n: &Notification, compact: bool) -> gtk::Widget {
    build(ctx, n, compact).root.upcast()
}

pub(crate) fn build(ctx: &Ctx, n: &Notification, compact: bool) -> Card {
    crate::install_css();
    let root = hbox(10);
    root.add_css_class("mj-notification");
    if compact {
        root.add_css_class("compact");
    }
    if n.urgency == Urgency::Critical {
        root.add_css_class("critical");
    }

    let glyph = IconView::new(n.icon.as_deref().map_or(Icon::Bell, Icon::from_name), 16).widget;
    glyph.add_css_class("mj-notify-glyph");
    glyph.set_valign(gtk::Align::Start);
    root.append(&glyph);

    let text = vbox(2);
    text.set_hexpand(true);
    root.append(&text);

    let head = hbox(6);
    let app = label(if n.app.is_empty() { "unknown app" } else { &n.app }, &["mj-caption"]);
    app.set_ellipsize(EllipsizeMode::End);
    app.set_max_width_chars(24);
    head.append(&app);
    head.append(&spacer());
    let age = label(&relative_age(n.timestamp, unix_now()), &["mj-caption", "mj-num"]);
    head.append(&age);
    let close = gtk::Button::builder()
        .child(&IconView::new(Icon::Close, 10).widget)
        .css_classes(["mj-icon-button", "flat", "mj-notify-close"])
        .tooltip_text("Remove from history")
        .valign(gtk::Align::Center)
        .build();
    close.update_property(&[gtk::accessible::Property::Label("Remove from history")]);
    let (c, id) = (ctx.clone(), n.id);
    close.connect_clicked(move |_| c.notifier.dismiss(id));
    head.append(&close);
    text.append(&head);

    if !n.summary.is_empty() {
        text.append(&wrapped(&n.summary, "mj-heading", 2));
    }
    if !n.body.is_empty() {
        text.append(&wrapped(&n.body, "mj-dim", if compact { 2 } else { 4 }));
    }

    if n.actions.iter().any(|(key, _)| key == "default") {
        root.set_cursor_from_name(Some("pointer"));
        let click = gtk::GestureClick::new();
        let c = ctx.clone();
        click.connect_released(move |_, _, _, _| c.notifier.invoke(id, "default"));
        root.add_controller(click);
    }
    let actions: Vec<_> = n.actions.iter().filter(|(key, _)| key != "default").collect();
    if !compact && !actions.is_empty() {
        let row = hbox(4);
        row.add_css_class("mj-notify-actions");
        for (key, name) in actions {
            let b = gtk::Button::with_label(name);
            let (c, key) = (ctx.clone(), key.clone());
            b.connect_clicked(move |_| c.notifier.invoke(id, &key));
            row.append(&b);
        }
        text.append(&row);
    }
    Card { root, age }
}

fn wrapped(text: &str, class: &str, lines: i32) -> gtk::Label {
    let l = label(text, &[class]);
    l.set_wrap(true);
    l.set_wrap_mode(WrapMode::WordChar);
    l.set_lines(lines);
    l.set_ellipsize(EllipsizeMode::End);

    l.set_max_width_chars(30);
    l
}
