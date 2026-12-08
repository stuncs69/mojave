mod card;
mod history;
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
pub use popups::popups;

pub const APP: AppSpec = AppSpec { id: "org.mojave.Notify", title: "Notifications", width: 400, height: 600 };

const STYLE: &str = include_str!("style.css");

fn install_css() {
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    if DONE.replace(true) {
        return;
    }
    let Some(display) = gtk::gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(STYLE);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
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
