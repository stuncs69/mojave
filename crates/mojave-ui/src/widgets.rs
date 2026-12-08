use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use gtk::prelude::*;

use crate::icons::{Icon, IconView};

pub fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

pub fn section(text: &str) -> gtk::Label {
    label(text, &["mj-section"])
}

pub fn caption(text: &str) -> gtk::Label {
    let l = label(text, &["mj-caption"]);
    l.set_wrap(true);
    l
}

pub fn kbd(text: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class("mj-kbd");
    l.set_valign(gtk::Align::Center);
    l
}

pub fn hbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}

pub fn vbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

pub fn spacer() -> gtk::Box {
    let b = hbox(0);
    b.set_hexpand(true);
    b
}

pub fn icon_button(icon: Icon, tooltip: &str) -> gtk::Button {
    let b = gtk::Button::builder()
        .child(&IconView::new(icon, 14).widget)
        .tooltip_text(tooltip)
        .css_classes(["mj-icon-button", "flat"])
        .valign(gtk::Align::Center)
        .build();
    b.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    b
}

pub fn button(icon: Option<Icon>, text: &str) -> gtk::Button {
    let row = hbox(6);
    if let Some(i) = icon {
        row.append(&IconView::new(i, 14).widget);
    }
    row.append(&gtk::Label::new(Some(text)));
    gtk::Button::builder().child(&row).build()
}

pub fn toolbar() -> gtk::Box {
    let b = hbox(4);
    b.add_css_class("mj-toolbar");
    b
}

pub fn empty_state(icon: Icon, title: &str, hint: &str) -> gtk::Box {
    let b = vbox(6);
    b.add_css_class("mj-empty");
    b.set_valign(gtk::Align::Center);
    b.set_halign(gtk::Align::Center);
    b.set_vexpand(true);
    b.append(&IconView::new(icon, 28).widget);
    let t = gtk::Label::new(Some(title));
    t.add_css_class("mj-heading");
    b.append(&t);
    let h = caption(hint);
    h.set_justify(gtk::Justification::Center);
    h.set_xalign(0.5);
    h.set_max_width_chars(36);
    b.append(&h);
    b
}

pub fn kv_row(key: &str) -> (gtk::Box, gtk::Label) {
    let row = hbox(8);
    row.add_css_class("mj-row");
    row.append(&label(key, &["mj-dim"]));
    row.append(&spacer());
    let v = label("", &["mj-num"]);
    v.set_selectable(true);
    v.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    row.append(&v);
    (row, v)
}

#[derive(Clone)]
pub struct Sparkline {
    pub widget: gtk::DrawingArea,
    data: Rc<RefCell<SparkData>>,
}

struct SparkData {
    values: VecDeque<f32>,
    capacity: usize,
    max: Option<f32>,
}

impl Sparkline {
    pub fn new(capacity: usize, fixed_max: Option<f32>, height: i32) -> Self {
        let data =
            Rc::new(RefCell::new(SparkData { values: VecDeque::with_capacity(capacity), capacity, max: fixed_max }));
        let widget = gtk::DrawingArea::builder().content_height(height).css_classes(["mj-spark"]).build();
        let d = data.clone();
        widget.set_draw_func(move |area, cr, w, h| {
            let d = d.borrow();
            if d.values.len() < 2 {
                return;
            }
            let (w, h) = (f64::from(w), f64::from(h));
            let max = d.max.unwrap_or_else(|| d.values.iter().copied().fold(1.0, f32::max)).max(f32::EPSILON);
            let step = w / (d.capacity.max(2) - 1) as f64;
            let x0 = w - step * (d.values.len() - 1) as f64;
            let y = |v: f32| h - 1.0 - f64::from((v / max).clamp(0.0, 1.0)) * (h - 2.0);
            let c = area.color();
            let (r, g, b) = (f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()));
            cr.move_to(x0, h);
            for (i, v) in d.values.iter().enumerate() {
                cr.line_to(x0 + step * i as f64, y(*v));
            }
            cr.line_to(w, h);
            cr.close_path();
            cr.set_source_rgba(r, g, b, 0.16);
            let _ = cr.fill();
            for (i, v) in d.values.iter().enumerate() {
                let x = x0 + step * i as f64;
                if i == 0 { cr.move_to(x, y(*v)) } else { cr.line_to(x, y(*v)) }
            }
            cr.set_source_rgba(r, g, b, f64::from(c.alpha()));
            cr.set_line_width(1.25);
            cr.set_line_join(gtk::cairo::LineJoin::Round);
            let _ = cr.stroke();
        });
        Self { widget, data }
    }

    pub fn push(&self, v: f32) {
        {
            let mut d = self.data.borrow_mut();
            if d.values.len() == d.capacity {
                d.values.pop_front();
            }
            d.values.push_back(v);
        }
        self.widget.queue_draw();
    }

    pub fn clear(&self) {
        self.data.borrow_mut().values.clear();
        self.widget.queue_draw();
    }
}

#[derive(Clone)]
pub struct MeterRow {
    pub widget: gtk::Box,
    pub bar: gtk::LevelBar,
    pub value: gtk::Label,
}

impl MeterRow {
    pub fn new(icon: Option<Icon>, name: &str) -> Self {
        let widget = hbox(8);
        widget.add_css_class("mj-meter-row");
        if let Some(i) = icon {
            widget.append(&IconView::new(i, 14).widget);
        }
        let l = label(name, &["mj-dim"]);
        l.set_width_chars(7);
        widget.append(&l);
        let bar = gtk::LevelBar::new();
        bar.set_hexpand(true);
        bar.set_valign(gtk::Align::Center);
        bar.set_min_value(0.0);
        bar.set_max_value(1.0);

        for name in ["low", "high", "full"] {
            bar.remove_offset_value(Some(name));
        }
        widget.append(&bar);
        let value = label("", &["mj-num"]);
        value.set_xalign(1.0);
        value.set_width_chars(10);
        widget.append(&value);
        Self { widget, bar, value }
    }

    pub fn set(&self, fraction: f64, text: &str, hot: f64) {
        self.bar.set_value(fraction.clamp(0.0, 1.0));
        self.value.set_text(text);
        if fraction >= hot { self.bar.add_css_class("mj-hot") } else { self.bar.remove_css_class("mj-hot") }
    }
}

#[derive(Clone)]
pub struct SliderRow {
    pub widget: gtk::Box,
    pub icon: IconView,
    pub scale: gtk::Scale,
    pub value: gtk::Label,
    updating: Rc<Cell<bool>>,
}

impl SliderRow {
    pub fn new(icon: Icon, accessible_name: &str) -> Self {
        let widget = hbox(8);
        let icon = IconView::new(icon, 14);
        widget.append(&icon.widget);
        let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.01);
        scale.set_draw_value(false);
        scale.set_hexpand(true);
        scale.update_property(&[gtk::accessible::Property::Label(accessible_name)]);
        widget.append(&scale);
        let value = label("", &["mj-num", "mj-dim"]);
        value.set_xalign(1.0);
        value.set_width_chars(4);
        widget.append(&value);
        let this = Self { widget, icon, scale, value, updating: Rc::new(Cell::new(false)) };
        let v = this.value.clone();
        this.scale.connect_value_changed(move |s| v.set_text(&format!("{:.0}%", s.value() * 100.0)));
        this
    }

    pub fn set_value(&self, v: f64) {
        self.updating.set(true);
        self.scale.set_value(v);
        self.value.set_text(&format!("{:.0}%", v * 100.0));
        self.updating.set(false);
    }

    pub fn connect_changed(&self, f: impl Fn(f64) + 'static) {
        let updating = self.updating.clone();
        self.scale.connect_value_changed(move |s| {
            if !updating.get() {
                f(s.value());
            }
        });
    }
}

#[derive(Clone)]
pub struct ToggleTile {
    pub button: gtk::ToggleButton,
    pub icon: IconView,
    pub title: gtk::Label,
    pub status: gtk::Label,
    updating: Rc<Cell<bool>>,
}

impl ToggleTile {
    pub fn new(icon: Icon, title: &str) -> Self {
        let row = hbox(9);
        let icon = IconView::new(icon, 16);
        row.append(&icon.widget);
        let text = vbox(0);
        text.set_valign(gtk::Align::Center);
        let t = label(title, &["mj-heading"]);
        let status = label("", &["mj-caption"]);
        status.set_ellipsize(gtk::pango::EllipsizeMode::End);
        text.append(&t);
        text.append(&status);
        row.append(&text);
        let button = gtk::ToggleButton::builder().child(&row).css_classes(["mj-tile"]).hexpand(true).build();
        Self { button, icon, title: t, status, updating: Rc::new(Cell::new(false)) }
    }

    pub fn set_active(&self, active: bool) {
        self.updating.set(true);
        self.button.set_active(active);
        self.updating.set(false);
    }

    pub fn connect_toggled(&self, f: impl Fn(bool) + 'static) {
        let updating = self.updating.clone();
        self.button.connect_toggled(move |b| {
            if !updating.get() {
                f(b.is_active());
            }
        });
    }
}

#[derive(Clone)]
pub struct Segmented {
    pub widget: gtk::Box,
    buttons: Rc<Vec<gtk::ToggleButton>>,
    updating: Rc<Cell<bool>>,
}

impl Segmented {
    pub fn new(items: &[(Option<Icon>, &str)]) -> Self {
        let widget = hbox(0);
        widget.add_css_class("linked");
        let mut buttons: Vec<gtk::ToggleButton> = Vec::with_capacity(items.len());
        for (icon, text) in items {
            let content = hbox(5);
            content.set_halign(gtk::Align::Center);
            if let Some(i) = icon {
                content.append(&IconView::new(*i, 13).widget);
            }
            if !text.is_empty() {
                content.append(&gtk::Label::new(Some(text)));
            }
            let b = gtk::ToggleButton::builder().child(&content).hexpand(true).build();
            if text.is_empty() {
                b.add_css_class("mj-icon-button");
            }
            if let Some(first) = buttons.first() {
                b.set_group(Some(first));
            }
            widget.append(&b);
            buttons.push(b);
        }
        Self { widget, buttons: Rc::new(buttons), updating: Rc::new(Cell::new(false)) }
    }

    pub fn set_tooltips(&self, tips: &[&str]) {
        for (b, t) in self.buttons.iter().zip(tips) {
            b.set_tooltip_text(Some(t));
            b.update_property(&[gtk::accessible::Property::Label(t)]);
        }
    }

    pub fn selected(&self) -> Option<usize> {
        self.buttons.iter().position(|b| b.is_active())
    }

    pub fn set_selected(&self, i: usize) {
        if let Some(b) = self.buttons.get(i) {
            self.updating.set(true);
            b.set_active(true);
            self.updating.set(false);
        }
    }

    pub fn connect_selected(&self, f: impl Fn(usize) + 'static) {
        let f = Rc::new(f);
        for (i, b) in self.buttons.iter().enumerate() {
            let f = f.clone();
            let updating = self.updating.clone();
            b.connect_toggled(move |b| {
                if b.is_active() && !updating.get() {
                    f(i);
                }
            });
        }
    }
}
