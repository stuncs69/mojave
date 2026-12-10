use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib};
use mojave_core::UiStyle;
use mojave_core::system::WindowInfo;
use mojave_ui::widgets::{caption, current_style, empty_state, follow_style, hbox, label, spacer, vbox};
use mojave_ui::{Ctx, Icon};

use crate::windows::{self, FocusFn};

const WIDTH: i32 = 520;
const ICON_SIZE: i32 = 20;
const RELEASE_POLL: std::time::Duration = std::time::Duration::from_millis(50);

const CSS: &str = "
.mj-switcher { padding: 6px; }
.mj-switcher list { background: transparent; }
.mj-switcher row { padding: 6px 10px; border-radius: 6px; }
.mj-switcher row:selected { background-color: @mj_accent; color: @mj_accent_fg; }
.mj-switcher row:selected .mj-caption { color: @mj_accent_fg; }
";

fn install_css() {
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
}

pub fn order(windows: &[WindowInfo]) -> Vec<WindowInfo> {
    let mut v = windows.to_vec();
    v.sort_by_key(|w| (!w.focused, w.recency));
    v
}

pub fn initial(ordered: &[WindowInfo]) -> usize {
    match ordered {
        [first, _, ..] if first.focused => 1,
        _ => 0,
    }
}

pub struct Switcher {
    popover: gtk::Popover,
    list: gtk::ListBox,
    scroller: gtk::ScrolledWindow,
    shown: RefCell<Vec<WindowInfo>>,
    held: Cell<bool>,
    preview: bool,
    focus: FocusFn,
}

impl Switcher {
    pub fn new(ctx: &Ctx, bar: &gtk::Widget, focus: FocusFn) -> Rc<Switcher> {
        install_css();
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Browse).build();
        list.set_activate_on_single_click(true);
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .child(&list)
            .build();
        scroller.set_size_request(WIDTH, -1);
        let card = vbox(0);
        card.add_css_class("mj-switcher");
        card.append(&head());
        card.append(&scroller);
        let popover = gtk::Popover::builder()
            .child(&card)
            .has_arrow(false)
            .position(gtk::PositionType::Bottom)
            .css_classes(["mj-bar-popover"])
            .build();
        popover.set_parent(bar);
        let s = Rc::new(Switcher {
            popover,
            list,
            scroller,
            shown: RefCell::default(),
            held: Cell::new(false),
            preview: ctx.preview,
            focus,
        });

        let weak = Rc::downgrade(&s);
        s.list.connect_row_activated(move |_, row| {
            if let Some(s) = weak.upgrade() {
                s.commit(row.index());
            }
        });

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&s);
        keys.connect_key_pressed(move |_, key, _, mods| {
            let Some(s) = weak.upgrade() else { return glib::Propagation::Proceed };
            if mods.intersects(s.hold_mask()) {
                s.held.set(true);
            }
            match key {
                gdk::Key::Tab | gdk::Key::KP_Tab if mods.contains(gdk::ModifierType::SHIFT_MASK) => s.step(-1),
                gdk::Key::ISO_Left_Tab | gdk::Key::Up | gdk::Key::KP_Up | gdk::Key::Left => s.step(-1),
                gdk::Key::Tab | gdk::Key::KP_Tab | gdk::Key::Down | gdk::Key::KP_Down | gdk::Key::Right => s.step(1),
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::space => s.commit(s.selected()),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        let weak = Rc::downgrade(&s);
        keys.connect_key_released(move |_, key, _, _| {
            if let Some(s) = weak.upgrade()
                && s.held.get()
                && s.is_hold_key(key)
            {
                s.commit(s.selected());
            }
        });
        s.popover.add_controller(keys);
        s
    }

    pub fn popover(&self) -> &gtk::Popover {
        &self.popover
    }

    pub fn popdown(&self) {
        self.popover.popdown();
    }

    pub fn toggle(self: &Rc<Self>, windows: &[WindowInfo]) {
        if self.popover.is_visible() {
            self.held.set(true);
            let back = self.modifiers().contains(gdk::ModifierType::SHIFT_MASK);
            return self.step(if back { -1 } else { 1 });
        }
        let ordered = order(windows);
        self.fill(&ordered);
        let start = initial(&ordered);
        *self.shown.borrow_mut() = ordered;
        self.held.set(self.modifiers().intersects(self.hold_mask()));
        self.place();
        self.popover.popup();
        self.select(start);
        if self.held.get() {
            self.watch_release();
        }
    }

    fn watch_release(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(RELEASE_POLL, move || {
            let Some(s) = weak.upgrade().filter(|s| s.popover.is_visible()) else { return glib::ControlFlow::Break };
            if s.modifiers().intersects(s.hold_mask()) {
                return glib::ControlFlow::Continue;
            }
            s.commit(s.selected());
            glib::ControlFlow::Break
        });
    }

    fn hold_mask(&self) -> gdk::ModifierType {
        if self.preview {
            gdk::ModifierType::CONTROL_MASK
        } else {
            gdk::ModifierType::SUPER_MASK | gdk::ModifierType::META_MASK | gdk::ModifierType::HYPER_MASK
        }
    }

    fn is_hold_key(&self, key: gdk::Key) -> bool {
        if self.preview {
            matches!(key, gdk::Key::Control_L | gdk::Key::Control_R)
        } else {
            matches!(key, gdk::Key::Super_L | gdk::Key::Super_R | gdk::Key::Meta_L | gdk::Key::Meta_R)
        }
    }

    fn modifiers(&self) -> gdk::ModifierType {
        self.popover
            .display()
            .default_seat()
            .and_then(|seat| seat.keyboard())
            .map_or(gdk::ModifierType::empty(), |kb| kb.modifier_state())
    }

    fn fill(&self, windows: &[WindowInfo]) {
        self.list.remove_all();
        if windows.is_empty() {
            let empty = empty_state(Icon::Tiles, "No open windows", "Windows you open appear here.");
            let row = gtk::ListBoxRow::builder().child(&empty).activatable(false).selectable(false).build();
            self.list.append(&row);
            return;
        }
        let console = current_style() == UiStyle::Console;
        for w in windows {
            let line = hbox(10);
            if !console {
                line.append(&windows::icon(&w.class, ICON_SIZE));
            }
            let text = if console { hbox(8) } else { vbox(0) };
            text.set_hexpand(true);
            let title = label(&w.title, &[]);
            title.set_xalign(0.0);
            title.set_ellipsize(gtk::pango::EllipsizeMode::End);
            text.append(&title);
            if !w.class.is_empty() && w.class != w.title {
                let class = label(&w.class, &["mj-caption"]);
                class.set_xalign(0.0);
                class.set_ellipsize(gtk::pango::EllipsizeMode::End);
                text.append(&class);
            }
            line.append(&text);
            let ws = label(&format!("Workspace {}", w.desktop + 1), &["mj-caption"]);
            ws.set_valign(gtk::Align::Center);
            line.append(&ws);
            let row = gtk::ListBoxRow::builder().child(&line).build();
            row.update_property(&[gtk::accessible::Property::Label(&format!(
                "{}, workspace {}",
                w.title,
                w.desktop + 1
            ))]);
            self.list.append(&row);
        }
    }

    fn selected(&self) -> i32 {
        self.list.selected_row().map_or(0, |r| r.index())
    }

    fn select(&self, index: usize) {
        if let Some(row) = self.list.row_at_index(index as i32).filter(|r| r.is_selectable()) {
            self.list.select_row(Some(&row));
            row.grab_focus();
        }
    }

    fn step(&self, by: i32) {
        let n = self.shown.borrow().len() as i32;
        if n > 0 {
            self.select((self.selected() + by).rem_euclid(n) as usize);
        }
    }

    fn commit(&self, index: i32) {
        if !self.popover.is_visible() {
            return;
        }
        let id = usize::try_from(index).ok().and_then(|i| self.shown.borrow().get(i).map(|w| w.id));
        self.popover.popdown();
        if let Some(id) = id {
            (self.focus)(id);
        }
    }

    fn place(&self) {
        let Some(bar) = self.popover.parent() else { return };
        let screen_h = if self.preview {
            bar.root().map(|r| r.upcast_ref::<gtk::Widget>().height())
        } else {
            bar.native()
                .and_then(|n| n.surface())
                .and_then(|s| s.display().monitor_at_surface(&s))
                .map(|m| m.geometry().height())
        }
        .unwrap_or(768);
        let room = (screen_h / 2).max(200);
        self.scroller.set_max_content_height(room);
        let height = self.scroller.measure(gtk::Orientation::Vertical, -1).1.min(room);
        let bar_h = bar.height();
        self.popover.set_offset(0, ((screen_h - height) / 3 - bar_h).max(24));
        self.popover.set_pointing_to(Some(&gdk::Rectangle::new(bar.width() / 2, 0, 1, bar_h)));
    }
}

fn head() -> gtk::Box {
    let head = hbox(8);
    head.add_css_class("mj-switcher-head");
    head.append(&label("Switch window", &["mj-heading"]));
    head.append(&spacer());
    let keys = caption("tab next  enter focus  esc close");
    head.append(&keys);
    let keys = keys.downgrade();
    follow_style(&head, move |head, style| {
        head.set_visible(matches!(style, UiStyle::Classic | UiStyle::Console));
        if let Some(k) = keys.upgrade() {
            k.set_visible(style == UiStyle::Console);
        }
    });
    head
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(id: u64, focused: bool, recency: u32) -> WindowInfo {
        WindowInfo { id, desktop: 0, title: String::new(), class: String::new(), focused, recency }
    }

    #[test]
    fn most_recent_first_and_starts_on_the_previous_window() {
        let ordered = order(&[win(1, false, 2), win(2, true, 0), win(3, false, 1), win(4, false, 3), win(5, false, 3)]);
        let ids: Vec<u64> = ordered.iter().map(|w| w.id).collect();
        assert_eq!(ids, [2, 3, 1, 4, 5]);
        assert_eq!(initial(&ordered), 1);
    }

    #[test]
    fn starts_on_the_first_window_when_none_is_focused() {
        let ordered = order(&[win(1, false, 1), win(2, false, 0)]);
        assert_eq!(ordered[0].id, 2);
        assert_eq!(initial(&ordered), 0);
        assert_eq!(initial(&order(&[win(7, true, 0)])), 0);
        assert_eq!(initial(&[]), 0);
    }
}
