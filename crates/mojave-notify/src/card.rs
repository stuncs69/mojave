use gtk::pango::{EllipsizeMode, WrapMode};
use gtk::prelude::*;
use mojave_core::UiStyle;
use mojave_core::notify::{Notification, Urgency, relative_age};
use mojave_core::style::Density;
use mojave_platform::clock::unix_now;
use mojave_ui::widgets::{Gap, button as text_button, follow_style, hbox, hstack, label, spacer, vstack};
use mojave_ui::{Ctx, Icon, IconView};

pub(crate) struct Card {
    pub root: gtk::Box,
    pub age: gtk::Label,
}

pub fn card(ctx: &Ctx, n: &Notification, compact: bool) -> gtk::Widget {
    build(ctx, n, compact).root.upcast()
}

pub(crate) fn build(ctx: &Ctx, n: &Notification, compact: bool) -> Card {
    crate::install_css(ctx);
    let root = hstack(Gap::Xl);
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

    let text = vstack(Gap::Xs);
    text.add_css_class("mj-notify-text");
    text.set_hexpand(true);
    root.append(&text);

    let head = hstack(Gap::Md);
    head.add_css_class("mj-notify-head");
    let app = label(if n.app.is_empty() { "unknown app" } else { &n.app }, &["mj-caption"]);
    app.set_ellipsize(EllipsizeMode::End);
    app.set_max_width_chars(24);
    head.append(&app);
    head.append(&spacer());
    let age = label(&relative_age(n.timestamp, unix_now()), &["mj-caption", "mj-num"]);
    head.append(&age);
    let close_icon = IconView::new(Icon::Close, 10).widget;
    let close_text = label("x", &[]);
    let close_content = hbox(0);
    close_content.append(&close_icon);
    close_content.append(&close_text);
    let close = gtk::Button::builder()
        .child(&close_content)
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
    let row = (!compact && !actions.is_empty()).then(|| {
        let row = hstack(Gap::Sm);
        row.add_css_class("mj-notify-actions");
        for (key, name) in actions {
            let b = text_button(None, name);
            let (c, key) = (ctx.clone(), key.clone());
            b.connect_clicked(move |_| c.notifier.invoke(id, &key));
            row.append(&b);
        }
        text.append(&row);
        row
    });

    let parts = Parts {
        glyph: glyph.downgrade(),
        head: head.downgrade(),
        text: text.downgrade(),
        close_icon: close_icon.downgrade(),
        close_text: close_text.downgrade(),
        actions: row.map(|r| r.downgrade()),
    };
    follow_style(&root, move |root, style| parts.restyle(root, style, compact));
    Card { root, age }
}

struct Parts {
    glyph: gtk::glib::WeakRef<gtk::DrawingArea>,
    head: gtk::glib::WeakRef<gtk::Box>,
    text: gtk::glib::WeakRef<gtk::Box>,
    close_icon: gtk::glib::WeakRef<gtk::DrawingArea>,
    close_text: gtk::glib::WeakRef<gtk::Label>,
    actions: Option<gtk::glib::WeakRef<gtk::Box>>,
}

impl Parts {
    fn restyle(&self, root: &gtk::Box, style: UiStyle, compact: bool) {
        let (Some(glyph), Some(head), Some(text), Some(close_icon), Some(close_text)) = (
            self.glyph.upgrade(),
            self.head.upgrade(),
            self.text.upgrade(),
            self.close_icon.upgrade(),
            self.close_text.upgrade(),
        ) else {
            return;
        };
        let console = style.metrics().text_first;
        glyph.set_visible(!console);
        close_icon.set_visible(!console);
        close_text.set_visible(console);

        let strip = !compact && style.metrics().surface.banded();
        if strip {
            root.set_orientation(gtk::Orientation::Vertical);
            root.set_spacing(0);
            move_to(&glyph, &head);
            move_to(&head, root);
            root.add_css_class("strip");
            head.add_css_class("mj-header");
        } else {
            root.set_orientation(gtk::Orientation::Horizontal);
            root.set_spacing(Gap::Xl.px(style));
            move_to(&head, &text);
            move_to(&glyph, root);
            root.remove_css_class("strip");
            head.remove_css_class("mj-header");
        }

        if let Some(row) = self.actions.as_ref().and_then(|r| r.upgrade()) {
            let soft = style.metrics().density == Density::Comfortable;
            row.set_homogeneous(soft);
            let mut child = row.first_child();
            while let Some(c) = child {
                c.set_hexpand(soft);
                child = c.next_sibling();
            }
        }
    }
}

fn move_to(w: &impl IsA<gtk::Widget>, to: &gtk::Box) {
    let w = w.upcast_ref::<gtk::Widget>();
    if let Some(p) = w.parent() {
        if p == *to.upcast_ref::<gtk::Widget>() && to.first_child().as_ref() == Some(w) {
            return;
        }
        if let Some(b) = p.downcast_ref::<gtk::Box>() {
            b.remove(w);
        }
    }
    to.prepend(w);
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
