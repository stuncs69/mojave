use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gtk::glib;
use gtk::prelude::*;
use mojave_core::ipc::Event;
use mojave_core::notify::{Notification, Urgency};
use mojave_platform::screenlock;
use mojave_ui::Ctx;

use crate::{Ages, card};

const WIDTH: i32 = 340;
const TRANSITION_MS: u32 = 150;

const GRACE: Duration = Duration::from_millis(1500);

pub fn popups(ctx: &Ctx) -> gtk::Widget {
    observed(ctx, |_| {})
}

pub(crate) fn observed(ctx: &Ctx, changed: impl Fn(usize) + 'static) -> gtk::Widget {
    crate::install_css(ctx);
    let stack = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .width_request(WIDTH)
        .halign(gtk::Align::End)
        .valign(gtk::Align::Start)
        .css_classes(["mj-notify-popups"])
        .build();
    let state = Rc::new(State {
        ctx: ctx.clone(),
        ages: Ages::attach(&stack),
        stack: stack.downgrade(),
        items: RefCell::default(),
        changed: Box::new(changed),
    });

    let weak = Rc::downgrade(&state);
    ctx.notifier.connect(move |e| {
        let Some(s) = weak.upgrade() else { return };
        match e {
            Event::Notification { notification, popup } => s.show(notification, *popup && !screenlock::active()),
            Event::NotificationClosed { id } => s.hide(*id, gtk::RevealerTransitionType::SlideUp),
            Event::NotificationsCleared => {
                let ids: Vec<u32> = s.items.borrow().iter().map(|p| p.id).collect();
                for id in ids {
                    s.hide(id, gtk::RevealerTransitionType::Crossfade);
                }
            }
            _ => {}
        }
    });

    stack.connect_destroy(move |_| state.items.borrow_mut().clear());
    stack.upcast()
}

struct State {
    ctx: Ctx,
    ages: Rc<Ages>,
    stack: glib::WeakRef<gtk::Box>,
    items: RefCell<Vec<Popup>>,
    changed: Box<dyn Fn(usize)>,
}

struct Popup {
    id: u32,
    revealer: gtk::Revealer,
    countdown: Option<Rc<Countdown>>,
}

impl State {
    fn show(self: &Rc<Self>, n: &Notification, popup: bool) {
        let Some(stack) = self.stack.upgrade() else { return };
        let existing = self.items.borrow().iter().position(|p| p.id == n.id);

        if let Some(i) = existing {
            let (card, countdown) = self.card(n);
            let mut items = self.items.borrow_mut();
            items[i].revealer.set_child(Some(&card));
            items[i].countdown = countdown;
            return;
        }
        if !popup {
            return;
        }
        let (card, countdown) = self.card(n);
        let revealer = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .transition_duration(crate::transition_ms(&self.ctx, TRANSITION_MS))
            .child(&card)
            .build();
        let weak_state = Rc::downgrade(self);
        revealer.connect_child_revealed_notify(move |r| {
            if !r.reveals_child()
                && !r.is_child_revealed()
                && let Some(s) = weak_state.upgrade()
                && let Some(stack) = s.stack.upgrade()
            {
                stack.remove(r);
                s.report(&stack);
            }
        });
        stack.prepend(&revealer);
        revealer.set_reveal_child(true);
        self.items.borrow_mut().insert(0, Popup { id: n.id, revealer, countdown });
        self.report(&stack);

        let max = self.ctx.config.get().notifications.max_visible.max(1) as usize;
        loop {
            let (id, last) = {
                let items = self.items.borrow();
                if items.len() <= max {
                    break;
                }
                let victim =
                    items.iter().skip(1).rposition(|p| p.countdown.is_some()).map_or(items.len() - 1, |i| i + 1);
                (items[victim].id, victim == items.len() - 1)
            };

            let transition =
                if last { gtk::RevealerTransitionType::Crossfade } else { gtk::RevealerTransitionType::SlideUp };
            self.hide(id, transition);
        }
    }

    fn card(self: &Rc<Self>, n: &Notification) -> (gtk::Box, Option<Rc<Countdown>>) {
        let c = card::build(&self.ctx, n, false);
        self.ages.track(&c.age, n.timestamp);
        let id = n.id;

        if !n.actions.iter().any(|(key, _)| key == "default") {
            let click = gtk::GestureClick::new();
            let weak = Rc::downgrade(self);
            click.connect_released(move |g, _, _, _| {
                g.set_state(gtk::EventSequenceState::Claimed);
                if let Some(s) = weak.upgrade() {
                    s.hide(id, gtk::RevealerTransitionType::SlideUp);
                }
            });
            c.root.add_controller(click);
        }

        let timeout = self.ctx.config.get().notifications.timeout_secs;

        if n.urgency == Urgency::Critical || timeout == 0 {
            return (c.root, None);
        }
        let weak = Rc::downgrade(self);
        let countdown = Countdown::new(
            Duration::from_secs(timeout.into()),
            Box::new(move || {
                if let Some(s) = weak.upgrade() {
                    s.hide(id, gtk::RevealerTransitionType::SlideUp);
                }
            }),
        );
        let hover = gtk::EventControllerMotion::new();
        let cd = Rc::downgrade(&countdown);
        hover.connect_enter(move |_, _, _| {
            if let Some(c) = cd.upgrade() {
                c.pause();
            }
        });
        let cd = Rc::downgrade(&countdown);
        hover.connect_leave(move |_| {
            if let Some(c) = cd.upgrade() {
                c.remaining.set(c.remaining.get().max(GRACE));
                c.resume();
            }
        });
        c.root.add_controller(hover);
        countdown.resume();
        (c.root, Some(countdown))
    }

    fn hide(&self, id: u32, transition: gtk::RevealerTransitionType) {
        let popup = {
            let mut items = self.items.borrow_mut();
            let Some(i) = items.iter().position(|p| p.id == id) else { return };
            items.remove(i)
        };
        popup.revealer.set_transition_type(transition);
        popup.revealer.set_reveal_child(false);
    }

    fn report(&self, stack: &gtk::Box) {
        let mut count = 0;
        let mut child = stack.first_child();
        while let Some(c) = child {
            count += 1;
            child = c.next_sibling();
        }
        (self.changed)(count);
    }
}

impl Drop for Countdown {
    fn drop(&mut self) {
        self.pause();
    }
}

struct Countdown {
    remaining: Cell<Duration>,
    started: Cell<Instant>,
    source: RefCell<Option<glib::SourceId>>,
    done: Box<dyn Fn()>,
}

impl Countdown {
    fn new(duration: Duration, done: Box<dyn Fn()>) -> Rc<Self> {
        Rc::new(Countdown {
            remaining: Cell::new(duration),
            started: Cell::new(Instant::now()),
            source: RefCell::default(),
            done,
        })
    }

    fn resume(self: &Rc<Self>) {
        if self.source.borrow().is_some() {
            return;
        }
        self.started.set(Instant::now());
        let weak: Weak<Self> = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(self.remaining.get(), move || {
            if let Some(c) = weak.upgrade() {
                c.source.take();
                (c.done)();
            }
        });
        self.source.replace(Some(id));
    }

    fn pause(&self) {
        if let Some(id) = self.source.take() {
            id.remove();
            self.remaining.set(self.remaining.get().saturating_sub(self.started.get().elapsed()));
        }
    }
}
