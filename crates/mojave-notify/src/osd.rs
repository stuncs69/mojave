use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use mojave_core::ipc::{Osd, OsdKind};
use mojave_ui::widgets::{hbox, label};
use mojave_ui::{Icon, IconView};

const HOLD: Duration = Duration::from_millis(1500);

pub struct Indicator {
    popover: gtk::Popover,
    parent: gtk::Widget,
    icon: IconView,
    bar: gtk::LevelBar,
    value: gtk::Label,
    timer: RefCell<Option<glib::SourceId>>,
}

pub fn indicator(parent: &impl IsA<gtk::Widget>) -> Rc<Indicator> {
    crate::install_css();
    let row = hbox(10);
    row.add_css_class("mj-osd");
    let icon = IconView::new(Icon::volume(0.0, false), 18);
    row.append(&icon.widget);
    let bar = gtk::LevelBar::new();
    bar.set_min_value(0.0);
    bar.set_max_value(1.0);
    bar.set_valign(gtk::Align::Center);
    bar.set_width_request(160);
    for name in ["low", "high", "full"] {
        bar.remove_offset_value(Some(name));
    }
    row.append(&bar);
    let value = label("", &["mj-num"]);
    value.set_xalign(1.0);
    value.set_width_chars(5);
    row.append(&value);

    let popover = gtk::Popover::builder()
        .autohide(false)
        .has_arrow(false)
        .can_focus(false)
        .can_target(false)
        .position(gtk::PositionType::Bottom)
        .css_classes(["mj-osd-host"])
        .child(&row)
        .build();
    popover.set_parent(parent);
    Rc::new(Indicator { popover, parent: parent.as_ref().clone(), icon, bar, value, timer: RefCell::default() })
}

impl Indicator {
    pub fn show(self: &Rc<Self>, osd: &Osd) {
        let level = osd.level.clamp(0.0, 1.0);
        let muted = osd.kind == OsdKind::Volume && osd.muted;
        self.icon.set(match osd.kind {
            OsdKind::Volume => Icon::volume(level, muted),
            OsdKind::Brightness => Icon::Brightness,
        });
        self.bar.set_value(if muted { 0.0 } else { f64::from(level) });
        let text = if muted { "Muted".to_owned() } else { format!("{}%", (level * 100.0).round() as u32) };
        self.value.set_text(&text);

        self.popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(
            self.parent.width() / 2,
            self.parent.height(),
            1,
            1,
        )));
        self.popover.popup();

        if let Some(id) = self.timer.take() {
            id.remove();
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(HOLD, move || {
            if let Some(me) = weak.upgrade() {
                me.timer.take();
                me.popover.popdown();
            }
        });
        self.timer.replace(Some(id));
    }
}
