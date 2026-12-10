mod card;
mod history;
mod osd;
mod popups;

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk::glib;
use gtk::prelude::*;
use mojave_core::notify::relative_age;
use mojave_platform::clock::unix_now;
use mojave_ui::standalone::AppSpec;

pub use card::card;
pub use history::history;
pub use osd::{Indicator, indicator};
pub use popups::popups;

pub fn popup_host(ctx: &mojave_ui::Ctx, parent: &impl IsA<gtk::Widget>) {
    install_css(ctx);
    let popover = gtk::Popover::builder()
        .autohide(false)
        .has_arrow(false)
        .can_focus(false)
        .halign(gtk::Align::End)
        .position(gtk::PositionType::Bottom)
        .css_classes(["mj-notify-host"])
        .build();
    popover.set_parent(parent);
    let anchor: gtk::Widget = parent.as_ref().clone();
    let host = popover.downgrade();
    let content = popups::observed(ctx, move |count| {
        let Some(host) = host.upgrade() else { return };
        if count == 0 {
            host.popdown();
        } else {
            host.set_pointing_to(Some(&gtk::gdk::Rectangle::new(anchor.width() - 8, anchor.height(), 1, 1)));
            host.popup();
        }
    });
    popover.set_child(Some(&content));
}

pub const APP: AppSpec =
    AppSpec { name: "mojave-notify", id: "org.mojave.Notify", title: "Notifications", width: 400, height: 600 };

const STYLE: &str = include_str!("style.css");
const LAYERS: mojave_ui::theme::StyleLayers = &[
    (mojave_core::UiStyle::Classic, include_str!("styles/classic.css")),
    (mojave_core::UiStyle::Soft, include_str!("styles/soft.css")),
    (mojave_core::UiStyle::Console, include_str!("styles/console.css")),
];

fn install_css(ctx: &mojave_ui::Ctx) {
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    if DONE.replace(true) {
        return;
    }
    ctx.theme.add_style_layers(LAYERS);
    let Some(display) = gtk::gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(STYLE);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
}

fn transition_ms(ctx: &mojave_ui::Ctx, modern: u32) -> u32 {
    match ctx.theme.style() {
        mojave_core::UiStyle::Modern => modern,
        s if s.metrics().motion => 200,
        _ => 0,
    }
}

struct Ages {
    owner: glib::WeakRef<gtk::Widget>,
    labels: RefCell<Vec<(glib::WeakRef<gtk::Label>, u64)>>,
    source: RefCell<Option<glib::SourceId>>,
}

impl Ages {
    fn attach(owner: &impl IsA<gtk::Widget>) -> Rc<Self> {
        let ages = Rc::new(Ages {
            owner: owner.upcast_ref().downgrade(),
            labels: RefCell::default(),
            source: RefCell::default(),
        });
        let a = ages.clone();
        owner.connect_map(move |_| {
            a.refresh();
            a.ensure_timer();
        });
        let a = ages.clone();
        owner.connect_unmap(move |_| a.stop());
        ages
    }

    fn track(self: &Rc<Self>, label: &gtk::Label, timestamp: u64) {
        self.labels.borrow_mut().push((label.downgrade(), timestamp));
        self.ensure_timer();
    }

    fn clear(&self) {
        self.labels.borrow_mut().clear();
    }

    fn refresh(&self) -> bool {
        let now = unix_now();
        let mut labels = self.labels.borrow_mut();
        labels.retain(|(label, ts)| match label.upgrade() {
            Some(l) => {
                l.set_text(&relative_age(*ts, now));
                true
            }
            None => false,
        });
        !labels.is_empty()
    }

    fn ensure_timer(self: &Rc<Self>) {
        let mapped = self.owner.upgrade().is_some_and(|w| w.is_mapped());
        if self.source.borrow().is_some() || !mapped || self.labels.borrow().is_empty() {
            return;
        }
        let weak: Weak<Self> = Rc::downgrade(self);
        let id = glib::timeout_add_seconds_local(30, move || {
            let Some(a) = weak.upgrade() else { return glib::ControlFlow::Break };
            if a.refresh() {
                glib::ControlFlow::Continue
            } else {
                a.source.take();
                glib::ControlFlow::Break
            }
        });
        self.source.replace(Some(id));
    }

    fn stop(&self) {
        if let Some(id) = self.source.take() {
            id.remove();
        }
    }
}
