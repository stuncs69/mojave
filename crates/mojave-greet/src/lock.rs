use std::cell::{Cell, RefCell};
use std::io;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use mojave_core::unlock::{self, UnlockResponse};
use mojave_ui::widgets::{hbox, label, spacer, vbox};
use mojave_ui::{Ctx, Icon, IconView};

use crate::users::User;
use crate::widgets::{self, Card, Clock, Field, LEAVE, Message};

const VERIFY_TIMEOUT: Duration = Duration::from_secs(60);

pub type Reply = Box<dyn FnOnce(io::Result<UnlockResponse>)>;

pub trait Verifier {
    fn verify(&self, password: String, reply: Reply);
}

pub struct SocketVerifier(pub PathBuf);

impl Verifier for SocketVerifier {
    fn verify(&self, password: String, reply: Reply) {
        let path = self.0.clone();
        glib::spawn_future_local(async move {
            let res = gio::spawn_blocking(move || unlock::verify(&path, password, VERIFY_TIMEOUT))
                .await
                .unwrap_or_else(|_| Err(io::Error::other("the password check thread panicked")));
            reply(res);
        });
    }
}

pub struct MockVerifier {
    password: String,
    failures: Cell<u32>,
}

impl MockVerifier {
    pub fn new(password: &str) -> Self {
        MockVerifier { password: password.into(), failures: Cell::new(0) }
    }
}

impl Verifier for MockVerifier {
    fn verify(&self, password: String, reply: Reply) {
        let ok = password == self.password;
        unlock::wipe(password);
        let resp = if ok {
            self.failures.set(0);
            UnlockResponse::Success
        } else {
            self.failures.set(self.failures.get() + 1);
            UnlockResponse::Failed { retry_in: if self.failures.get() > 3 { 5 } else { 0 } }
        };
        glib::timeout_add_local_once(Duration::from_millis(500), move || reply(Ok(resp)));
    }
}

struct Inner {
    verifier: Rc<dyn Verifier>,
    card: gtk::Box,
    field: Field,
    message: Message,
    notifications: gtk::Box,
    notifications_label: gtk::Label,
    busy: Cell<bool>,
    cooldown: RefCell<Option<glib::SourceId>>,
    unlocked: RefCell<Vec<Box<dyn Fn()>>>,
}

pub struct LockScreen {
    pub widget: gtk::Widget,
    inner: Rc<Inner>,
}

impl LockScreen {
    pub fn connect_unlocked(&self, f: impl Fn() + 'static) {
        self.inner.unlocked.borrow_mut().push(Box::new(f));
    }

    pub fn set_notifications(&self, count: u32) {
        let i = &self.inner;
        i.notifications.set_visible(count > 0);
        i.notifications_label.set_text(&match count {
            1 => "1 notification".to_owned(),
            n => format!("{n} notifications"),
        });
    }
}

impl Inner {
    fn set_busy(&self, busy: bool) {
        self.busy.set(busy);
        self.field.entry.set_editable(!busy);
        self.field.show_busy(busy);
    }

    fn cooling_down(&self) -> bool {
        self.cooldown.borrow().is_some()
    }

    fn submit(self: &Rc<Self>) {
        if self.busy.get() || self.cooling_down() {
            return;
        }
        let password = self.field.entry.text().to_string();
        if password.is_empty() {
            return;
        }
        self.field.entry.set_text("");
        self.message.set("", false);
        self.set_busy(true);
        let weak = Rc::downgrade(self);
        self.verifier.verify(
            password,
            Box::new(move |res| {
                if let Some(i) = weak.upgrade() {
                    i.answered(res);
                }
            }),
        );
    }

    fn answered(self: &Rc<Self>, res: io::Result<UnlockResponse>) {
        if matches!(res, Ok(UnlockResponse::Success)) {
            return self.leave();
        }
        self.set_busy(false);
        match res {
            Ok(UnlockResponse::Failed { retry_in }) => {
                self.field.shake();
                self.wait("Incorrect password.", retry_in);
            }
            Ok(UnlockResponse::Wait { retry_in }) => self.wait("Too many attempts.", retry_in),
            Ok(UnlockResponse::Error { message }) => self.message.set(&message, true),
            Err(e) => self.message.set(&format!("Couldn't check the password: {e}"), true),
            Ok(UnlockResponse::Success) => unreachable!(),
        }
        self.field.entry.grab_focus();
    }

    fn wait(self: &Rc<Self>, reason: &'static str, secs: u32) {
        if let Some(old) = self.cooldown.take() {
            old.remove();
        }
        if secs == 0 {
            return self.message.set(reason, true);
        }
        let left = Rc::new(Cell::new(secs));
        let show = move |i: &Inner, left: u32| i.message.set(&format!("{reason} Try again in {left} s."), true);
        show(self, secs);
        self.field.submit.set_sensitive(false);
        self.field.entry.set_editable(false);
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_seconds_local(1, move || {
            let Some(i) = weak.upgrade() else { return glib::ControlFlow::Break };
            left.set(left.get() - 1);
            if left.get() > 0 {
                show(&i, left.get());
                return glib::ControlFlow::Continue;
            }
            i.cooldown.take();
            i.message.set(reason, true);
            i.field.submit.set_sensitive(true);
            i.field.entry.set_editable(true);
            i.field.entry.grab_focus();
            glib::ControlFlow::Break
        });
        self.cooldown.replace(Some(id));
    }

    fn leave(self: &Rc<Self>) {
        self.field.show_busy(false);
        self.card.add_css_class("mj-greeter-leaving");
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(LEAVE, move || {
            if let Some(i) = weak.upgrade() {
                for f in i.unlocked.borrow().iter() {
                    f();
                }
            }
        });
    }

    fn clear(&self) {
        if !self.busy.get() && !self.cooling_down() {
            self.field.entry.set_text("");
            self.message.set("", false);
        }
    }
}

fn on<W: IsA<gtk::Widget>>(w: &Weak<Inner>, f: impl Fn(&Rc<Inner>) + 'static) -> impl Fn(&W) + 'static {
    let w = w.clone();
    move |_| {
        if let Some(i) = w.upgrade() {
            f(&i);
        }
    }
}

fn chip(icon: Icon, text: &gtk::Label) -> gtk::Box {
    let chip = widgets::chip();
    let icon = IconView::decorative(icon, 14).widget;
    icon.set_margin_start(8);
    chip.append(&icon);
    chip.append(text);
    chip.set_valign(gtk::Align::End);
    chip
}

pub fn cover(ctx: &Ctx) -> gtk::Widget {
    widgets::backdrop(ctx).upcast()
}

pub fn build(ctx: &Ctx, verifier: Rc<dyn Verifier>, user: &User) -> LockScreen {
    let overlay = widgets::backdrop(ctx);
    let time = Clock::new(ctx).root;

    let avatar = widgets::avatar();
    avatar.set_text(&widgets::initial(user.display_name()));
    avatar.set_margin_bottom(8);
    let name = widgets::name_label();
    name.set_text(user.display_name());
    let who = vbox(4);
    who.append(&avatar);
    who.append(&name);
    if user.full_name.is_some() {
        let login = label(&user.name, &["mj-caption"]);
        widgets::align_start_in_console(&login);
        who.append(&login);
    }

    let field = Field::new("Unlock");
    let message = Message::new();
    let [caps, layout_row] = widgets::keyboard_status();
    let host = widgets::hostname();
    let card = if host.is_empty() {
        Card::new("Unlock".into(), "locked".into())
    } else {
        Card::new(format!("Unlock {host}"), format!("{host} locked"))
    };
    card.root.set_valign(gtk::Align::Start);
    card.body.append(&who);
    card.entry.append(&field.root);
    card.body.append(&card.entry);
    card.body.append(&message.root);
    card.body.append(&caps);
    card.body.append(&layout_row);
    card.body.append(&widgets::keys(&[("enter", "unlock"), ("esc", "clear")]));
    let row = hbox(0);
    row.append(&spacer());
    row.append(&card.root);
    row.append(&spacer());

    let notifications_label = label("", &["mj-caption"]);
    let notifications = chip(Icon::Bell, &notifications_label);
    notifications.set_visible(false);
    let host = chip(Icon::Lock, &label(&host, &["mj-caption"]));
    let bottom = hbox(12);
    bottom.set_vexpand(true);
    bottom.set_margin_start(16);
    bottom.set_margin_end(16);
    bottom.set_margin_bottom(16);
    bottom.append(&notifications);
    bottom.append(&spacer());
    bottom.append(&host);

    let lower = vbox(0);
    lower.append(&row);
    lower.append(&bottom);
    let layout = vbox(0);
    layout.set_homogeneous(true);
    layout.append(&time);
    layout.append(&lower);
    overlay.add_overlay(&layout);

    let inner = Rc::new(Inner {
        verifier,
        card: card.root,
        field,
        message,
        notifications,
        notifications_label,
        busy: Cell::new(false),
        cooldown: RefCell::new(None),
        unlocked: RefCell::new(Vec::new()),
    });
    let w = Rc::downgrade(&inner);
    inner.field.entry.connect_activate(on(&w, |i| i.submit()));
    inner.field.submit.connect_clicked(on(&w, |i| i.submit()));
    let keys = gtk::EventControllerKey::new();
    let kw = w.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key != gdk::Key::Escape {
            return glib::Propagation::Proceed;
        }
        if let Some(i) = kw.upgrade() {
            i.clear();
        }
        glib::Propagation::Stop
    });
    overlay.add_controller(keys);
    overlay.connect_map(on(&w, |i| {
        i.field.entry.grab_focus();
    }));

    LockScreen { widget: overlay.upcast(), inner }
}
