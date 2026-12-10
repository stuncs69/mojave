use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use mojave_core::UiStyle;
use mojave_core::greet::{GreetRequest, GreetResponse, PowerAction};
use mojave_platform::desktop_entry::{self, SessionEntry};
use mojave_ui::widgets::{
    button, console_text, current_style, follow_style, hbox, icon_button, icon_button_text, label, spacer, vbox,
};
use mojave_ui::{Ctx, Icon, IconView};

use crate::backend::Backend;
use crate::flow::{Effect, Flow};
use crate::state::GreeterState;
use crate::users::User;
use crate::widgets::{self, Card, Clock, Field, LEAVE, Message};

const STARTING: Duration = Duration::from_millis(350);

pub struct GreeterOptions {
    pub backend: Rc<dyn Backend>,
    pub users: Vec<User>,
    pub sessions: Vec<SessionEntry>,
    pub state_path: Option<PathBuf>,
    pub hint: Option<String>,
    pub notice: Option<String>,
}

struct Identity {
    avatar: gtk::Label,
    name: gtk::Label,
    login: gtk::Label,
    switch: gtk::MenuButton,
}

struct Power {
    stack: gtk::Stack,
    confirm_label: gtk::Label,
    confirm: [gtk::Button; 2],
    pending: Cell<Option<PowerAction>>,
}

struct Inner {
    backend: Rc<dyn Backend>,
    flow: RefCell<Flow>,
    users: Vec<User>,
    sessions: Vec<SessionEntry>,
    state_path: Option<PathBuf>,
    user: Cell<usize>,
    session: Cell<usize>,
    card: gtk::Box,
    starting_chip: gtk::Box,
    starting: gtk::Label,
    starting_spinner: gtk::Spinner,
    identity: Identity,
    field: Field,
    message: Message,
    session_button: gtk::MenuButton,
    session_label: gtk::Label,
    power: Power,
    done: RefCell<Vec<Box<dyn Fn()>>>,
}

pub struct Greeter {
    pub widget: gtk::Widget,
    inner: Rc<Inner>,
}

impl Greeter {
    pub fn connect_done(&self, f: impl Fn() + 'static) {
        self.inner.done.borrow_mut().push(Box::new(f));
    }

    pub fn reset(&self) {
        self.inner.reset();
    }
}

fn fill_picker(list: &gtk::Box, popover: &gtk::Popover, items: &[String], selected: usize, pick: Rc<dyn Fn(usize)>) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
    for (i, text) in items.iter().enumerate() {
        let row = hbox(8);
        let mark: gtk::Widget = if current_style() == UiStyle::Console {
            label(if i == selected { "*" } else { " " }, &["mj-accent-text"]).upcast()
        } else {
            let mark = IconView::new(Icon::Check, 14).widget;
            mark.set_opacity(if i == selected { 1.0 } else { 0.0 });
            mark.upcast()
        };
        row.append(&mark);
        row.append(&label(text, &[]));
        let button = gtk::Button::builder().child(&row).css_classes(["flat"]).build();
        let (p, pick) = (popover.clone(), pick.clone());
        button.connect_clicked(move |_| {
            p.popdown();
            pick(i);
        });
        list.append(&button);
    }
}

fn picker(
    button: &gtk::MenuButton,
    items: Vec<String>,
    selected: impl Fn() -> usize + 'static,
    pick: impl Fn(usize) + 'static,
) {
    let list = vbox(0);
    list.add_css_class("mj-greeter-picker");
    let popover = gtk::Popover::builder().child(&list).has_arrow(false).build();
    let pick: Rc<dyn Fn(usize)> = Rc::new(pick);
    let p = popover.clone();
    popover.connect_show(move |_| fill_picker(&list, &p, &items, selected(), pick.clone()));
    button.set_popover(Some(&popover));
}

impl Inner {
    fn has_users(&self) -> bool {
        !self.users.is_empty()
    }

    fn has_sessions(&self) -> bool {
        !self.sessions.is_empty()
    }

    fn set_busy(&self, busy: bool) {
        let users = !busy && self.has_users();
        self.field.entry.set_sensitive(self.has_users());
        self.field.entry.set_editable(users);
        self.identity.switch.set_sensitive(users);
        self.session_button.set_sensitive(!busy);
        self.field.submit.set_sensitive(users && self.has_sessions());
        self.field.show_busy(busy);
    }

    fn set_message(&self, text: &str, error: bool) {
        self.message.set(text, error);
    }

    fn selected_user(&self) -> Option<&User> {
        self.users.get(self.user.get())
    }

    fn selected_session(&self) -> Option<&SessionEntry> {
        self.sessions.get(self.session.get())
    }

    fn show_identity(&self) {
        let id = &self.identity;
        let Some(user) = self.selected_user() else {
            id.avatar.set_visible(false);
            id.name.set_text("No user accounts found");
            id.login.set_text("Add an account, then restart mojave-login.");
            id.switch.set_visible(false);
            return;
        };
        id.avatar.set_text(&widgets::initial(user.display_name()));
        id.avatar.set_visible(current_style() != UiStyle::Console);
        id.name.set_text(user.display_name());
        id.login.set_text(if user.full_name.is_some() { user.name.as_str() } else { "" });
        id.login.set_visible(user.full_name.is_some());
        id.switch.set_visible(self.users.len() > 1);
    }

    fn show_session(&self) {
        let text = self.selected_session().map_or("No sessions", |s| s.name.as_str());
        self.session_label.set_text(text);
    }

    fn empty_state(&self) {
        if self.has_users() && !self.has_sessions() {
            let dirs: Vec<String> = desktop_entry::session_dirs().iter().map(|d| d.display().to_string()).collect();
            self.set_message(&format!("No sessions found in {}.", dirs.join(", ")), true);
        }
    }

    fn reset(self: &Rc<Self>) {
        if !self.flow.borrow().is_idle() {
            let effects = self.flow.borrow_mut().cancel();
            self.apply(effects);
        }
        self.card.remove_css_class("mj-greeter-leaving");
        self.starting_chip.remove_css_class("mj-shown");
        self.starting_spinner.set_spinning(false);
        self.set_message("", false);
        self.empty_state();
        self.field.entry.set_text("");
        self.field.set_prompt("", true);
        self.set_busy(false);
        self.power.stack.set_visible_child_name("buttons");
        self.field.entry.grab_focus();
    }

    fn select_user(self: &Rc<Self>, i: usize) {
        if i == self.user.get() {
            return;
        }
        self.user.set(i);
        self.show_identity();
        self.reset();
    }

    fn select_session(&self, i: usize) {
        self.session.set(i);
        self.show_session();
        self.field.entry.grab_focus();
    }

    fn activate(self: &Rc<Self>) {
        let text = self.field.entry.text().to_string();
        self.field.entry.set_text("");
        let effects = if self.flow.borrow().is_idle() {
            let (Some(user), Some(session)) = (self.selected_user(), self.selected_session()) else { return };
            let cmd = vec!["/bin/sh".into(), "-c".into(), session.exec.clone()];
            let env =
                vec![format!("XDG_SESSION_DESKTOP={}", session.id), format!("XDG_CURRENT_DESKTOP={}", session.name)];
            let user = user.name.clone();
            self.set_message("", false);
            self.flow.borrow_mut().submit(&user, text, cmd, env)
        } else {
            self.flow.borrow_mut().answer(text)
        };
        self.apply(effects);
    }

    fn cancel(self: &Rc<Self>) {
        self.power.stack.set_visible_child_name("buttons");
        let effects = self.flow.borrow_mut().cancel();
        self.apply(effects);
    }

    fn apply(self: &Rc<Self>, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Send(req) => self.send(req),
                Effect::ShowPrompt { secret, text } => {
                    self.field.set_prompt(&text, secret);
                    self.field.entry.grab_focus();
                }
                Effect::Message { text, error } => self.set_message(&text, error),
                Effect::ClearInput => self.field.entry.set_text(""),
                Effect::Rejected => self.field.shake(),
                Effect::Busy(b) => {
                    self.set_busy(b);
                    if !b {
                        self.field.entry.grab_focus();
                    }
                }
                Effect::Done => self.finish(),
            }
        }
    }

    fn send(self: &Rc<Self>, req: GreetRequest) {
        let ignore = req == GreetRequest::CancelSession;
        let epoch = self.flow.borrow().epoch();
        let weak: Weak<Inner> = Rc::downgrade(self);
        self.backend.send(
            req,
            Box::new(move |r| {
                let Some(inner) = weak.upgrade() else { return };
                if ignore || inner.flow.borrow().epoch() != epoch {
                    return;
                }
                let effects = inner.flow.borrow_mut().on_response(r);
                inner.apply(effects);
            }),
        );
    }

    fn finish(self: &Rc<Self>) {
        if let Some(path) = &self.state_path {
            let state = GreeterState {
                last_user: self.selected_user().map(|u| u.name.clone()),
                last_session: self.selected_session().map(|s| s.id.clone()),
            };
            if let Err(e) = state.save(path) {
                eprintln!("mojave-greet: saving {}: {e}", path.display());
            }
        }
        self.card.add_css_class("mj-greeter-leaving");
        let name = self.selected_session().map_or("your session", |s| s.name.as_str());
        self.starting.set_text(&format!("Starting {name}…"));
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(LEAVE, move || {
            let Some(inner) = weak.upgrade() else { return };
            inner.starting_spinner.set_spinning(true);
            inner.starting_chip.add_css_class("mj-shown");
            let weak = Rc::downgrade(&inner);
            glib::timeout_add_local_once(STARTING, move || {
                if let Some(inner) = weak.upgrade() {
                    for f in inner.done.borrow().iter() {
                        f();
                    }
                }
            });
        });
    }

    fn power(self: &Rc<Self>, action: PowerAction) {
        self.power.stack.set_visible_child_name("buttons");
        let weak = Rc::downgrade(self);
        self.backend.send(
            GreetRequest::Power { action },
            Box::new(move |r| {
                let Some(inner) = weak.upgrade() else { return };
                match r {
                    Ok(GreetResponse::Error { description, .. }) => inner.set_message(&description, true),
                    Err(e) => inner.set_message(&e.to_string(), true),
                    Ok(_) => {}
                }
            }),
        );
    }

    fn confirm_power(&self, action: PowerAction) {
        let verb = if action == PowerAction::Reboot { "Restart" } else { "Shut down" };
        self.power.pending.set(Some(action));
        self.power.confirm_label.set_text(&format!("{verb} now?"));
        let [reboot, poweroff] = &self.power.confirm;
        reboot.set_visible(action == PowerAction::Reboot);
        poweroff.set_visible(action != PowerAction::Reboot);
        self.power.stack.set_visible_child_name("confirm");
    }
}

fn identity() -> (gtk::Box, Identity) {
    let avatar = widgets::avatar();
    let name = widgets::name_label();
    let login =
        gtk::Label::builder().css_classes(["mj-caption"]).wrap(true).justify(gtk::Justification::Center).build();
    let switch = gtk::MenuButton::builder().has_frame(false).css_classes(["mj-caption"]).build();
    follow_style(&switch, |b, s| {
        if s == UiStyle::Console {
            b.set_child(Some(&widgets::bracketed("switch user")));
        } else {
            b.set_label("Switch user");
        }
    });
    let line = hbox(6);
    widgets::align_start_in_console(&line);
    line.append(&login);
    line.append(&switch);
    let root = vbox(4);
    root.append(&avatar);
    avatar.set_margin_bottom(8);
    root.append(&name);
    root.append(&line);
    (root, Identity { avatar, name, login, switch })
}

fn power(host: &str) -> (gtk::Box, Power, [gtk::Button; 4]) {
    let suspend = icon_button(Icon::Sleep, "Suspend");
    let restart = icon_button(Icon::Restart, "Restart");
    let shutdown = icon_button_text(Icon::Power, "Shut down", "shut down");
    let buttons = hbox(2);
    buttons.append(&suspend);
    buttons.append(&restart);
    buttons.append(&shutdown);

    let confirm_label = label("", &[]);
    confirm_label.set_margin_start(4);
    let cancel = button(None, "Cancel");
    cancel.add_css_class("flat");
    let confirm = ["Restart", "Shut down"].map(|verb| {
        let b = button(None, verb);
        b.add_css_class("mj-primary");
        b
    });
    let confirm_row = hbox(6);
    confirm_row.append(&confirm_label);
    confirm_row.append(&cancel);
    confirm_row.append(&confirm[0]);
    confirm_row.append(&confirm[1]);

    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .hhomogeneous(false)
        .interpolate_size(true)
        .build();
    follow_style(&stack, |st, s| st.set_transition_duration(if s.metrics().motion { 200 } else { 0 }));
    stack.add_named(&buttons, Some("buttons"));
    stack.add_named(&confirm_row, Some("confirm"));

    let chip = widgets::chip();
    if !host.is_empty() {
        chip.append(&label(host, &["mj-caption"]));
    }
    chip.append(&stack);
    let power = Power { stack, confirm_label, confirm, pending: Cell::new(None) };
    (chip, power, [suspend, restart, shutdown, cancel])
}

fn on<W: IsA<gtk::Widget>>(w: &Weak<Inner>, f: impl Fn(&Rc<Inner>) + 'static) -> impl Fn(&W) + 'static {
    let w = w.clone();
    move |_| {
        if let Some(i) = w.upgrade() {
            f(&i);
        }
    }
}

pub fn build(ctx: &Ctx, opts: GreeterOptions) -> Greeter {
    let state = opts.state_path.as_deref().map(GreeterState::load).unwrap_or_default();

    let overlay = widgets::backdrop(ctx);
    let time = Clock::new(ctx).root;
    let (who, identity) = identity();
    let field = Field::new("Log in");
    field.submit.set_tooltip_text(Some("Log in"));
    let message = Message::new();
    let [caps, layout_row] = widgets::keyboard_status();

    let host = widgets::hostname();
    let card = if host.is_empty() {
        Card::new("Log in".into(), "login".into())
    } else {
        Card::new(format!("Log in to {host}"), format!("{host} login"))
    };
    card.body.append(&who);
    card.entry.append(&field.prompt);
    card.entry.append(&field.root);
    card.body.append(&card.entry);
    card.body.append(&message.root);
    card.body.append(&caps);
    card.body.append(&layout_row);
    if let Some(hint) = &opts.hint {
        let hint = label(hint, &["mj-caption"]);
        follow_style(&hint, |h, s| h.set_xalign(if s == UiStyle::Console { 0.0 } else { 0.5 }));
        hint.set_wrap(true);
        hint.set_max_width_chars(34);
        card.body.append(&hint);
    }
    card.body.append(&widgets::keys(&[("enter", "log in"), ("esc", "cancel"), ("tab", "next")]));

    let session_label = label("", &[]);
    let session_row = hbox(6);
    session_row.append(&session_label);
    session_row.append(&IconView::decorative(Icon::ChevronDown, 12).widget);
    session_row.append(&console_text("v]", &["mj-bracket"]));
    let session_button =
        gtk::MenuButton::builder().child(&session_row).has_frame(false).direction(gtk::ArrowType::Up).build();
    session_button.update_property(&[gtk::accessible::Property::Label("Session")]);
    let session_chip = hbox(0);
    session_chip.add_css_class("mj-greeter-chip");
    if opts.sessions.len() > 1 {
        session_chip.append(&session_button);
    } else {
        session_row.remove(&session_label);
        session_chip.append(&session_label);
    }
    session_chip.set_valign(gtk::Align::End);

    let (power_chip, power, [suspend, restart, shutdown, cancel]) = power(&host);
    power_chip.set_valign(gtk::Align::End);
    let bottom = hbox(12);
    bottom.set_vexpand(true);
    bottom.set_margin_start(16);
    bottom.set_margin_end(16);
    bottom.set_margin_bottom(16);
    bottom.append(&session_chip);
    bottom.append(&spacer());
    bottom.append(&power_chip);

    let starting_spinner = gtk::Spinner::new();
    let starting = label("", &[]);
    let starting_chip = hbox(8);
    starting_chip.add_css_class("mj-greeter-chip");
    starting_chip.add_css_class("mj-greeter-starting");
    starting_chip.set_can_target(false);
    starting_spinner.set_margin_start(6);
    follow_style(&starting_spinner, |w, s| w.set_visible(s != UiStyle::Console));
    starting_chip.append(&starting_spinner);
    starting_chip.append(&starting);
    starting_chip.set_halign(gtk::Align::Center);
    starting_chip.set_valign(gtk::Align::Center);
    let panel = gtk::Overlay::new();
    panel.set_child(Some(&card.root));
    panel.add_overlay(&starting_chip);
    panel.set_hexpand(false);
    panel.set_valign(gtk::Align::Start);
    let row = hbox(0);
    row.append(&spacer());
    row.append(&panel);
    row.append(&spacer());

    let lower = vbox(0);
    lower.append(&row);
    lower.append(&bottom);
    let layout = vbox(0);
    layout.set_homogeneous(true);
    layout.append(&time);
    layout.append(&lower);
    overlay.add_overlay(&layout);

    let user = state.last_user.as_ref().and_then(|u| opts.users.iter().position(|x| &x.name == u)).unwrap_or(0);
    let session = state
        .last_session
        .as_ref()
        .and_then(|s| opts.sessions.iter().position(|x| &x.id == s))
        .or_else(|| opts.sessions.iter().position(|x| x.id == "mojave"))
        .unwrap_or(0);

    let inner = Rc::new(Inner {
        backend: opts.backend,
        flow: RefCell::new(Flow::new()),
        users: opts.users,
        sessions: opts.sessions,
        state_path: opts.state_path,
        user: Cell::new(user),
        session: Cell::new(session),
        card: card.root,
        starting_chip,
        starting,
        starting_spinner,
        identity,
        field,
        message,
        session_button,
        session_label,
        power,
        done: RefCell::new(Vec::new()),
    });
    inner.show_identity();
    inner.show_session();
    inner.set_busy(false);
    inner.empty_state();
    if let Some(notice) = &opts.notice {
        inner.set_message(notice, true);
    }

    let w = Rc::downgrade(&inner);
    let names: Vec<String> = inner.users.iter().map(|u| u.display_name().to_owned()).collect();
    let (sel, pick) = (w.clone(), w.clone());
    picker(
        &inner.identity.switch,
        names,
        move || sel.upgrade().map_or(0, |i| i.user.get()),
        move |n| {
            if let Some(i) = pick.upgrade() {
                i.select_user(n);
            }
        },
    );
    let sessions: Vec<String> = inner.sessions.iter().map(|s| s.name.clone()).collect();
    let (sel, pick) = (w.clone(), w.clone());
    picker(
        &inner.session_button,
        sessions,
        move || sel.upgrade().map_or(0, |i| i.session.get()),
        move |n| {
            if let Some(i) = pick.upgrade() {
                i.select_session(n);
            }
        },
    );

    inner.field.entry.connect_activate(on(&w, |i| i.activate()));
    inner.field.submit.connect_clicked(on(&w, |i| i.activate()));
    suspend.connect_clicked(on(&w, |i| i.power(PowerAction::Suspend)));
    restart.connect_clicked(on(&w, |i| i.confirm_power(PowerAction::Reboot)));
    shutdown.connect_clicked(on(&w, |i| i.confirm_power(PowerAction::Poweroff)));
    cancel.connect_clicked(on(&w, |i| {
        i.power.pending.set(None);
        i.power.stack.set_visible_child_name("buttons");
    }));
    for confirm in &inner.power.confirm {
        confirm.connect_clicked(on(&w, |i| {
            if let Some(action) = i.power.pending.take() {
                i.power(action);
            }
        }));
    }
    let iw = w.clone();
    follow_style(&inner.card, move |_, _| {
        if let Some(i) = iw.upgrade() {
            i.show_identity();
        }
    });

    let keys = gtk::EventControllerKey::new();
    let kw = w.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key != gtk::gdk::Key::Escape {
            return glib::Propagation::Proceed;
        }
        if let Some(i) = kw.upgrade() {
            i.cancel();
        }
        glib::Propagation::Stop
    });
    overlay.add_controller(keys);

    overlay.connect_map(on(&w, |i| {
        i.field.entry.grab_focus();
    }));

    Greeter { widget: overlay.upcast(), inner }
}
