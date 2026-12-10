use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::gdk;
use gtk::prelude::*;
use mojave_core::system::WindowInfo;
use mojave_ui::widgets::{hbox, label};
use mojave_ui::{Icon, IconView};

pub type FocusFn = Rc<dyn Fn(u64)>;

const ICON_SIZE: i32 = 14;
const TITLED: usize = 4;

const CSS: &str = "
window.mojave .mj-statusbar button.mj-win { min-height: 20px; padding: 0 6px; color: @mj_fg_muted; }
window.mojave .mj-statusbar button.mj-win.focused { color: @mj_fg; box-shadow: inset 0 -2px @mj_accent; }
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

pub fn icon(class: &str, size: i32) -> gtk::Widget {
    let lower = class.to_ascii_lowercase();
    if let Some(display) = gdk::Display::default() {
        let theme = gtk::IconTheme::for_display(&display);
        if let Some(name) = [lower.as_str(), class].into_iter().find(|n| !n.is_empty() && theme.has_icon(n)) {
            return gtk::Image::builder().icon_name(name).pixel_size(size).build().upcast();
        }
    }
    let glyph = match lower.as_str() {
        "mojave-files" => Icon::Folder,
        "mojave-settings" => Icon::Gear,
        "mojave-monitor" => Icon::Monitor,
        c if c.contains("term") || matches!(c, "alacritty" | "kitty" | "foot" | "st-256color") => Icon::Terminal,
        _ => Icon::Apps,
    };
    IconView::new(glyph, size).widget.upcast()
}

struct Entry {
    id: u64,
    class: String,
    button: gtk::Button,
    icon: gtk::Box,
    title: gtk::Label,
}

pub struct WindowList {
    pub widget: gtk::Box,
    entries: RefCell<Vec<Entry>>,
    text_only: Cell<bool>,
    focus: FocusFn,
}

impl WindowList {
    pub fn new(focus: FocusFn) -> Rc<WindowList> {
        install_css();
        let widget = hbox(2);
        widget.set_valign(gtk::Align::Center);
        widget.add_css_class("mj-windows");
        Rc::new(WindowList { widget, entries: RefCell::default(), text_only: Cell::new(false), focus })
    }

    pub fn set_text_only(&self, on: bool) {
        if self.text_only.replace(on) != on {
            for e in self.entries.borrow().iter() {
                e.icon.set_visible(!on);
            }
        }
    }

    pub fn set(&self, windows: &[&WindowInfo]) {
        let mut old = self.entries.take();
        let mut next = Vec::with_capacity(windows.len());
        let mut prev: Option<gtk::Button> = None;
        let titled = windows.len() <= TITLED;
        for w in windows {
            let entry = match old.iter().position(|e| e.id == w.id) {
                Some(i) => old.swap_remove(i),
                None => self.build(w),
            };
            if entry.class != w.class {
                if let Some(child) = entry.icon.first_child() {
                    entry.icon.remove(&child);
                }
                entry.icon.append(&icon(&w.class, ICON_SIZE));
            }
            let entry = Entry { class: w.class.clone(), ..entry };
            if entry.title.text() != w.title {
                entry.title.set_text(&w.title);
                entry.button.set_tooltip_text(Some(&w.title));
                entry.button.update_property(&[gtk::accessible::Property::Label(&w.title)]);
            }
            entry.title.set_visible(titled || w.focused || self.text_only.get());
            entry.title.set_max_width_chars(if w.focused { 32 } else { 16 });
            if w.focused {
                entry.button.add_css_class("focused");
            } else {
                entry.button.remove_css_class("focused");
            }
            self.widget.reorder_child_after(&entry.button, prev.as_ref());
            prev = Some(entry.button.clone());
            next.push(entry);
        }
        for e in old {
            self.widget.remove(&e.button);
        }
        *self.entries.borrow_mut() = next;
    }

    fn build(&self, w: &WindowInfo) -> Entry {
        let icon_slot = hbox(0);
        icon_slot.append(&icon(&w.class, ICON_SIZE));
        icon_slot.set_visible(!self.text_only.get());
        let title = label("", &[]);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let content = hbox(5);
        content.append(&icon_slot);
        content.append(&title);
        let button = gtk::Button::builder().child(&content).css_classes(["mj-win", "mj-bar-item"]).build();
        let (focus, id) = (self.focus.clone(), w.id);
        button.connect_clicked(move |_| focus(id));
        self.widget.append(&button);
        Entry { id: w.id, class: w.class.clone(), button, icon: icon_slot, title }
    }
}
