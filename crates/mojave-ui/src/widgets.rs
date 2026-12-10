use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use mojave_core::UiStyle;

use crate::icons::{Icon, IconView};

type StyleFn = Rc<dyn Fn(&gtk::Widget, UiStyle)>;
type Follower = (glib::WeakRef<gtk::Widget>, StyleFn);

thread_local! {
    static STYLE: Cell<UiStyle> = const { Cell::new(UiStyle::Modern) };
    static FOLLOWERS: RefCell<(Vec<Follower>, usize)> = const { RefCell::new((Vec::new(), 64)) };
}

pub fn current_style() -> UiStyle {
    STYLE.get()
}

pub fn follow_style<W: IsA<gtk::Widget>>(w: &W, f: impl Fn(&W, UiStyle) + 'static) {
    f(w, current_style());
    let f: StyleFn = Rc::new(move |w, s| {
        if let Some(w) = w.downcast_ref::<W>() {
            f(w, s);
        }
    });
    FOLLOWERS.with_borrow_mut(|(list, prune_at)| {
        if list.len() >= *prune_at {
            list.retain(|(w, _)| w.upgrade().is_some());
            *prune_at = (list.len() * 2).max(64);
        }
        list.push((w.upcast_ref::<gtk::Widget>().downgrade(), f));
    });
}

pub(crate) fn style_changed(style: UiStyle) {
    STYLE.set(style);
    let live: Vec<_> = FOLLOWERS.with_borrow_mut(|(list, _)| {
        list.retain(|(w, _)| w.upgrade().is_some());
        list.iter().filter_map(|(w, f)| Some((w.upgrade()?, f.clone()))).collect()
    });
    for (w, f) in live {
        f(&w, style);
    }
}

const SWITCH_ON: &str = "[ on  ]";
const SWITCH_OFF: &str = "[ off ]";

fn text_toggle(real: &impl IsA<glib::Object>, on: String, off: String) -> gtk::ToggleButton {
    let t = gtk::ToggleButton::builder()
        .css_classes(["mj-text-toggle", "flat"])
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Start)
        .visible(false)
        .build();
    t.connect_active_notify(move |t| {
        let active = t.is_active();
        t.set_label(if active { &on } else { &off });
        if active { t.add_css_class("mj-on") } else { t.remove_css_class("mj-on") }
    });
    real.bind_property("active", &t, "active").bidirectional().sync_create().build();
    t.notify("active");
    t
}

#[derive(Clone)]
pub struct Switch {
    pub widget: gtk::Box,
    pub switch: gtk::Switch,
    updating: Rc<Cell<bool>>,
}

impl Switch {
    pub fn new() -> Self {
        let widget = hbox(0);
        widget.add_css_class("mj-switch");
        widget.set_valign(gtk::Align::Center);
        let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
        let text = text_toggle(&switch, SWITCH_ON.into(), SWITCH_OFF.into());
        widget.append(&switch);
        widget.append(&text);
        let (s, t) = (switch.clone(), text.clone());
        follow_style(&widget, move |_, style| {
            s.set_visible(style != UiStyle::Console);
            t.set_visible(style == UiStyle::Console);
        });
        Self { widget, switch, updating: Rc::new(Cell::new(false)) }
    }

    pub fn is_active(&self) -> bool {
        self.switch.is_active()
    }

    pub fn set_active(&self, active: bool) {
        self.updating.set(true);
        self.switch.set_active(active);
        self.updating.set(false);
    }

    pub fn set_accessible_label(&self, label: &str) {
        for w in [self.switch.upcast_ref::<gtk::Widget>(), &self.widget.last_child().expect("text toggle")] {
            w.update_property(&[gtk::accessible::Property::Label(label)]);
        }
    }

    pub fn connect_toggled(&self, f: impl Fn(bool) + 'static) {
        let updating = self.updating.clone();
        self.switch.connect_active_notify(move |s| {
            if !updating.get() {
                f(s.is_active());
            }
        });
    }
}

impl Default for Switch {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone)]
pub struct Check {
    pub widget: gtk::Box,
    pub check: gtk::CheckButton,
    updating: Rc<Cell<bool>>,
}

impl Check {
    pub fn new(label: &str) -> Self {
        let widget = hbox(0);
        widget.add_css_class("mj-check");
        widget.set_valign(gtk::Align::Center);
        let check = gtk::CheckButton::new();
        if !label.is_empty() {
            check.set_label(Some(label));
        }
        let sep = if label.is_empty() { "" } else { " " };
        let text = text_toggle(&check, format!("[x]{sep}{label}"), format!("[ ]{sep}{label}"));
        widget.append(&check);
        widget.append(&text);
        let (c, t) = (check.clone(), text.clone());
        follow_style(&widget, move |_, style| {
            c.set_visible(style != UiStyle::Console);
            t.set_visible(style == UiStyle::Console);
        });
        Self { widget, check, updating: Rc::new(Cell::new(false)) }
    }

    pub fn is_active(&self) -> bool {
        self.check.is_active()
    }

    pub fn set_active(&self, active: bool) {
        self.updating.set(true);
        self.check.set_active(active);
        self.updating.set(false);
    }

    pub fn connect_toggled(&self, f: impl Fn(bool) + 'static) {
        let updating = self.updating.clone();
        self.check.connect_toggled(move |c| {
            if !updating.get() {
                f(c.is_active());
            }
        });
    }
}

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

pub fn console_text(text: &str, classes: &[&str]) -> gtk::Label {
    let l = label(text, classes);
    follow_style(&l, |l, s| l.set_visible(s == UiStyle::Console));
    l
}

pub fn icon_button(icon: Icon, tooltip: &str) -> gtk::Button {
    let word = tooltip.split_whitespace().next().unwrap_or_default().to_lowercase();
    icon_button_text(icon, tooltip, &word)
}

pub fn icon_button_text(icon: Icon, tooltip: &str, console: &str) -> gtk::Button {
    let content = hbox(0);
    content.set_halign(gtk::Align::Center);
    content.append(&IconView::decorative(icon, 14).widget);
    content.append(&console_text(&format!("[{console}]"), &[]));
    let b = gtk::Button::builder()
        .child(&content)
        .tooltip_text(tooltip)
        .css_classes(["mj-icon-button", "flat"])
        .valign(gtk::Align::Center)
        .build();
    b.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    b
}

pub fn button(icon: Option<Icon>, text: &str) -> gtk::Button {
    button_with_label(icon, text).0
}

pub fn button_with_label(icon: Option<Icon>, text: &str) -> (gtk::Button, gtk::Label) {
    let row = hbox(6);
    row.append(&console_text("[", &["mj-bracket"]));
    if let Some(i) = icon {
        row.append(&IconView::decorative(i, 14).widget);
    }
    let l = gtk::Label::new(Some(text));
    row.append(&l);
    row.append(&console_text("]", &["mj-bracket"]));
    follow_style(&row, |row, s| row.set_spacing(if s == UiStyle::Console { 0 } else { 6 }));
    (gtk::Button::builder().child(&row).build(), l)
}

pub fn nav_button(icon: Icon, text: &str) -> (gtk::Button, gtk::Label) {
    let row = hbox(6);
    row.append(&IconView::decorative(icon, 14).widget);
    let l = gtk::Label::new(Some(text));
    row.append(&l);
    (gtk::Button::builder().child(&row).css_classes(["flat"]).build(), l)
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
    b.append(&IconView::decorative(icon, 28).widget);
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
            widget.append(&IconView::decorative(i, 14).widget);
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
        let icon = IconView::decorative(icon, 14);
        widget.append(&icon.widget);
        let short: String = accessible_name.chars().take(3).flat_map(char::to_lowercase).collect();
        widget.append(&console_text(&short, &["mj-dim"]));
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
        let mark = console_text("[ ]", &["mj-mark"]);
        row.append(&mark);
        let icon = IconView::decorative(icon, 16);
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
        let (tx, i) = (text.clone(), icon.widget.clone());
        follow_style(&row, move |r, s| {
            let (row_dir, text_dir) = match s {
                UiStyle::Soft => (gtk::Orientation::Vertical, gtk::Orientation::Vertical),
                UiStyle::Console => (gtk::Orientation::Horizontal, gtk::Orientation::Horizontal),
                _ => (gtk::Orientation::Horizontal, gtk::Orientation::Vertical),
            };
            r.set_orientation(row_dir);
            r.set_spacing(match s {
                UiStyle::Soft => 6,
                UiStyle::Console => 8,
                _ => 9,
            });
            i.set_halign(if s == UiStyle::Soft { gtk::Align::Start } else { gtk::Align::Center });
            tx.set_orientation(text_dir);
            tx.set_spacing(if s == UiStyle::Console { 8 } else { 0 });
        });
        button.connect_active_notify(move |b| mark.set_text(if b.is_active() { "[x]" } else { "[ ]" }));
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
                let view = if text.is_empty() { IconView::new(*i, 13) } else { IconView::decorative(*i, 13) };
                content.append(&view.widget);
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
