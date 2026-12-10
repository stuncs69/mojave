use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use gtk::prelude::*;
use mojave_core::ipc::Event;
use mojave_core::time::LocalTime;
use mojave_platform::clock::{from_unix, unix_now};
use mojave_ui::widgets::{
    Gap, animate_revealer, button, caption, empty_state, header, hstack, label, section, spacer, vbox,
};
use mojave_ui::{Ctx, Icon, IconView};

use crate::{Ages, card};

pub fn history(ctx: &Ctx) -> gtk::Widget {
    crate::install_css(ctx);
    let root = vbox(0);
    root.add_css_class("mj-notify-history");
    root.set_width_request(360);
    root.set_hexpand(true);
    root.set_vexpand(true);

    let bar = header();
    bar.append(&label("Notifications", &["mj-heading"]));
    let total = label("", &["mj-num", "mj-faint"]);
    bar.append(&total);
    let fresh = label("", &["mj-num", "mj-dim"]);
    bar.append(&fresh);
    bar.append(&spacer());
    let dnd_icon = IconView::new(Icon::Bell, 14);
    let dnd = gtk::ToggleButton::builder()
        .child(&dnd_icon.widget)
        .css_classes(["mj-icon-button", "flat", "mj-notify-dnd"])
        .tooltip_text("Do not disturb")
        .valign(gtk::Align::Center)
        .build();
    dnd.update_property(&[gtk::accessible::Property::Label("Do not disturb")]);
    bar.append(&dnd);
    let clear = button(None, "Clear all");
    clear.add_css_class("flat");
    clear.set_valign(gtk::Align::Center);
    bar.append(&clear);
    root.append(&bar);

    let banner_row = hstack(Gap::Md);
    banner_row.add_css_class("mj-notify-banner");
    banner_row.append(&IconView::new(Icon::BellOff, 12).widget);
    banner_row.append(&caption("Do not disturb: only critical notifications pop up."));
    let banner =
        gtk::Revealer::builder().transition_type(gtk::RevealerTransitionType::SlideDown).child(&banner_row).build();
    animate_revealer(&banner);
    root.append(&banner);

    let list = vbox(0);
    let scroll =
        gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&list).build();
    let empty =
        empty_state(Icon::Bell, "No notifications", "Notifications from apps and mojavectl notify appear here.");
    let pages = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(120)
        .vexpand(true)
        .build();
    pages.add_named(&scroll, Some("list"));
    pages.add_named(&empty, Some("empty"));
    pages.set_visible_child_name("empty");
    root.append(&pages);

    let state = Rc::new(State {
        ctx: ctx.clone(),
        ages: Ages::attach(&root),
        list,
        pages,
        total,
        fresh,
        clear: clear.clone(),
        dnd: dnd.clone(),
        dnd_icon,
        banner,
        unseen: RefCell::default(),
        syncing: Cell::new(false),
        mapped: Cell::new(false),
    });
    state.sync_dnd(ctx.notifier.store().do_not_disturb);

    let weak = Rc::downgrade(&state);
    dnd.connect_toggled(move |b| {
        let Some(s) = weak.upgrade() else { return };
        if s.syncing.get() {
            return;
        }
        let on = b.is_active();
        s.ctx.notifier.set_dnd(on);
        s.ctx.config.update(|c| c.notifications.do_not_disturb = on);
    });
    let c = ctx.clone();
    clear.connect_clicked(move |_| c.notifier.clear());

    let weak = Rc::downgrade(&state);
    ctx.notifier.connect(move |e| {
        let Some(s) = weak.upgrade() else { return };
        match e {
            Event::Notification { notification, .. } => {
                if s.mapped.get() {
                    s.unseen.borrow_mut().insert(notification.id);
                    s.ctx.notifier.mark_all_read();
                    s.rebuild();
                }
            }
            Event::NotificationClosed { id } => {
                s.unseen.borrow_mut().remove(id);
                if s.mapped.get() {
                    s.rebuild();
                }
            }
            Event::NotificationsCleared => {
                s.unseen.borrow_mut().clear();
                if s.mapped.get() {
                    s.rebuild();
                }
            }
            Event::DoNotDisturb { enabled } => s.sync_dnd(*enabled),
            _ => {}
        }
    });

    let weak = Rc::downgrade(&state);
    ctx.config.connect_changed(move |config| {
        let Some(s) = weak.upgrade() else { return };
        let wanted = config.notifications.do_not_disturb;
        let current = s.ctx.notifier.store().do_not_disturb;
        if wanted != current {
            s.ctx.notifier.set_dnd(wanted);
        }
    });

    let weak = Rc::downgrade(&state);
    root.connect_unmap(move |_| {
        if let Some(s) = weak.upgrade() {
            s.mapped.set(false);
        }
    });

    root.connect_map(move |_| state.shown());
    root.upcast()
}

struct State {
    ctx: Ctx,
    ages: Rc<Ages>,
    list: gtk::Box,
    pages: gtk::Stack,
    total: gtk::Label,
    fresh: gtk::Label,
    clear: gtk::Button,
    dnd: gtk::ToggleButton,
    dnd_icon: IconView,
    banner: gtk::Revealer,
    unseen: RefCell<HashSet<u32>>,
    syncing: Cell<bool>,
    mapped: Cell<bool>,
}

impl State {
    fn shown(&self) {
        self.mapped.set(true);
        *self.unseen.borrow_mut() = self.ctx.notifier.store().history().filter(|n| !n.read).map(|n| n.id).collect();
        self.ctx.notifier.mark_all_read();
        self.rebuild();
    }

    fn sync_dnd(&self, enabled: bool) {
        self.syncing.set(true);
        self.dnd.set_active(enabled);
        self.syncing.set(false);
        self.dnd_icon.set(if enabled { Icon::BellOff } else { Icon::Bell });
        self.banner.set_reveal_child(enabled);
    }

    fn rebuild(&self) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        self.ages.clear();
        let now = unix_now() as i64;
        let (today, yesterday) = (from_unix(now), from_unix(now - 86_400));
        let store = self.ctx.notifier.store();
        let unseen = self.unseen.borrow();
        let mut day = None;
        let mut fresh = 0;
        for n in store.history() {
            let t = from_unix(n.timestamp as i64);
            if day != Some((t.year, t.day_of_year)) {
                day = Some((t.year, t.day_of_year));
                self.list.append(&section(&day_label(&t, &today, &yesterday)));
            }
            let c = card::build(&self.ctx, n, true);
            if unseen.contains(&n.id) {
                c.root.add_css_class("unseen");
                fresh += 1;
            }
            self.ages.track(&c.age, n.timestamp);
            self.list.append(&c.root);
        }
        let count = store.history().len();
        self.total.set_text(&count.to_string());
        self.total.set_visible(count > 0 && fresh == 0);
        self.fresh.set_text(&format!("{fresh} new"));
        self.fresh.set_visible(fresh > 0);
        self.clear.set_sensitive(count > 0);
        self.pages.set_visible_child_name(if count > 0 { "list" } else { "empty" });
    }
}

fn day_label(t: &LocalTime, today: &LocalTime, yesterday: &LocalTime) -> String {
    let same = |a: &LocalTime, b: &LocalTime| a.year == b.year && a.day_of_year == b.day_of_year;
    if same(t, today) {
        "Today".into()
    } else if same(t, yesterday) {
        "Yesterday".into()
    } else if t.year == today.year {
        t.short_date()
    } else {
        format!("{} {}", t.short_date(), t.year)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(year: i32, day_of_year: u32, weekday: u32, month: u32, day: u32) -> LocalTime {
        LocalTime { year, day_of_year, weekday, month, day, ..LocalTime::default() }
    }

    #[test]
    fn day_labels() {
        let today = day(2026, 342, 2, 12, 8);
        let yesterday = day(2026, 341, 1, 12, 7);
        assert_eq!(day_label(&today, &today, &yesterday), "Today");
        assert_eq!(day_label(&yesterday, &today, &yesterday), "Yesterday");
        assert_eq!(day_label(&day(2026, 340, 0, 12, 6), &today, &yesterday), "Sun 06 Dec");

        assert_eq!(day_label(&day(2025, 342, 1, 12, 8), &today, &yesterday), "Mon 08 Dec 2025");
    }
}
