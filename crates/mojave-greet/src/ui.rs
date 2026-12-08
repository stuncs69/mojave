use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Once;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, glib};
use mojave_core::greet::{GreetRequest, GreetResponse, PowerAction};
use mojave_platform::desktop_entry::{self, SessionEntry};
use mojave_ui::wallpaper::WallpaperView;
use mojave_ui::widgets::{hbox, icon_button, label, spacer, vbox};
use mojave_ui::{Ctx, Icon, IconView};

use crate::backend::Backend;
use crate::flow::{Effect, Flow};
use crate::state::GreeterState;
use crate::users::User;

const CSS: &str = "
.mj-greeter-fade {
  background-image: linear-gradient(to bottom, alpha(@mj_bg, 0.6), alpha(@mj_bg, 0) 42%, alpha(@mj_bg, 0) 72%, alpha(@mj_bg, 0.55));
}
.mj-greeter-clock { font-size: 4.6em; font-weight: 200; letter-spacing: -0.02em; font-feature-settings: \"tnum\"; }
.mj-greeter-date { font-size: 1.15em; color: @mj_fg_muted; }
.mj-greeter {
  padding: 26px 28px 22px;
  transition: opacity 160ms cubic-bezier(0.16, 1, 0.3, 1), transform 160ms cubic-bezier(0.16, 1, 0.3, 1);
}
.mj-greeter.mj-greeter-leaving { opacity: 0; transform: translateY(-14px); }
.mj-greeter-avatar {
  min-width: 56px;
  min-height: 56px;
  border-radius: 9999px;
  border: 2px solid @mj_accent;
  color: @mj_accent;
  font-size: 1.9em;
  font-weight: 400;
}
.mj-greeter-name { font-size: 1.4em; font-weight: 600; }
window.mojave box.mj-greeter-field {
  border: 1px solid @mj_border;
  border-radius: 5px;
  background-color: @mj_sunken;
  padding: 3px;
}
window.mojave box.mj-greeter-field:focus-within { border-color: @mj_accent; }
window.mojave box.mj-greeter-field > entry,
window.mojave box.mj-greeter-field > entry:focus-within { border: none; background: none; min-height: 28px; }
window.mojave box.mj-greeter-field > button { min-width: 30px; min-height: 28px; padding: 0; border-radius: 3px; }
@keyframes mj-greeter-shake {
  0% { transform: translateX(0); }
  20% { transform: translateX(-9px); }
  40% { transform: translateX(8px); }
  60% { transform: translateX(-5px); }
  80% { transform: translateX(3px); }
  100% { transform: translateX(0); }
}
window.mojave box.mj-greeter-field.mj-shake { animation: mj-greeter-shake 320ms ease-out; }
.mj-greeter-chip {
  background-color: alpha(@mj_elevated, 0.88);
  border: 1px solid @mj_border;
  border-radius: 6px;
  padding: 3px;
}
.mj-greeter-chip > label { padding: 0 8px; min-height: 24px; }
.mj-greeter-starting { opacity: 0; transition: opacity 160ms ease-out; }
.mj-greeter-starting.mj-shown { opacity: 1; }
window.mojave .mj-greeter-chip > menubutton > button { padding: 0 6px; min-height: 24px; }
window.mojave .mj-greeter-picker button { padding: 3px 8px; min-height: 24px; }
";

const LEAVE: Duration = Duration::from_millis(170);
const STARTING: Duration = Duration::from_millis(350);
const SHAKE: Duration = Duration::from_millis(360);

fn install_css() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Some(display) = gdk::Display::default() else { return };
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    });
}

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

struct Field {
    root: gtk::Box,
    prompt: gtk::Label,
    entry: gtk::Entry,
    submit: gtk::Button,
    submit_stack: gtk::Stack,
    spinner: gtk::Spinner,
}

struct Message {
    root: gtk::Box,
    icon: gtk::Widget,
    text: gtk::Label,
}

struct Power {
    stack: gtk::Stack,
    confirm_label: gtk::Label,
    confirm: gtk::Button,
    pending: Cell<Option<PowerAction>>,
}

struct Inner {
    ctx: Ctx,
    backend: Rc<dyn Backend>,
    flow: RefCell<Flow>,
    users: Vec<User>,
    sessions: Vec<SessionEntry>,
    state_path: Option<PathBuf>,
    user: Cell<usize>,
    session: Cell<usize>,
    clock: gtk::Label,
    date: gtk::Label,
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
    tick: RefCell<Option<glib::SourceId>>,
    shake: RefCell<Option<glib::SourceId>>,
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

fn hostname() -> String {
    let mut buf = [0u8; 256];
    if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
        return String::new();
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let full = String::from_utf8_lossy(&buf[..end]);
    full.split('.').next().unwrap_or_default().to_owned()
}

fn initial(u: &User) -> String {
    let source = u.full_name.as_deref().unwrap_or(&u.name);
    source.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_default()
}

fn keyboard_layout(k: &gdk::Device) -> Option<String> {
    if k.find_property("layout-names").is_none() || k.find_property("active-layout-index").is_none() {
        return None;
    }
    let names = k.property::<glib::StrV>("layout-names");
    let index = usize::try_from(k.property::<i32>("active-layout-index")).ok()?;
    names.get(index).map(|n| n.to_string()).filter(|n| !n.is_empty())
}

fn display_name(u: &User) -> &str {
    u.full_name.as_deref().unwrap_or(&u.name)
}

fn fill_picker(list: &gtk::Box, popover: &gtk::Popover, items: &[String], selected: usize, pick: Rc<dyn Fn(usize)>) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
    for (i, text) in items.iter().enumerate() {
        let row = hbox(8);
        let mark = IconView::new(Icon::Check, 14).widget;
        mark.set_opacity(if i == selected { 1.0 } else { 0.0 });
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
        self.field.spinner.set_spinning(busy);
        self.field.submit_stack.set_visible_child_name(if busy { "busy" } else { "go" });
    }

    fn set_message(&self, text: &str, error: bool) {
        self.message.text.set_text(text);
        self.message.root.set_visible(!text.is_empty());
        self.message.icon.set_visible(error);
        if error {
            self.message.root.add_css_class("mj-accent-text");
        } else {
            self.message.root.remove_css_class("mj-accent-text");
        }
    }

    fn update_clock(&self) {
        let now = self.ctx.clock.now();
        self.clock.set_text(&now.clock(false));
        self.date.set_text(&now.long_date());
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
        id.avatar.set_text(&initial(user));
        id.name.set_text(display_name(user));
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
        self.field.entry.set_placeholder_text(Some("Password"));
        self.field.prompt.set_visible(false);
        self.field.entry.set_visibility(false);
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

    fn shake(self: &Rc<Self>) {
        if let Some(old) = self.shake.take() {
            old.remove();
        }
        self.field.root.remove_css_class("mj-shake");
        self.field.root.add_css_class("mj-shake");
        let w = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(SHAKE, move || {
            if let Some(i) = w.upgrade() {
                i.shake.take();
                i.field.root.remove_css_class("mj-shake");
            }
        });
        self.shake.replace(Some(id));
    }

    fn apply(self: &Rc<Self>, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Send(req) => self.send(req),
                Effect::ShowPrompt { secret, text } => {
                    let prompt = text.trim().trim_end_matches(':').trim();
                    let standard = prompt.is_empty() || prompt.eq_ignore_ascii_case("password");
                    self.field.prompt.set_text(text.trim());
                    self.field.prompt.set_visible(!standard);
                    self.field.entry.set_placeholder_text(Some(if standard { "Password" } else { prompt }));
                    self.field.entry.set_visibility(!secret);
                    self.field.entry.grab_focus();
                }
                Effect::Message { text, error } => self.set_message(&text, error),
                Effect::ClearInput => self.field.entry.set_text(""),
                Effect::Rejected => self.shake(),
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
        self.power.confirm.set_label(verb);
        self.power.stack.set_visible_child_name("confirm");
    }
}

fn identity() -> (gtk::Box, Identity) {
    let avatar = gtk::Label::builder()
        .css_classes(["mj-greeter-avatar"])
        .halign(gtk::Align::Center)
        .xalign(0.5)
        .yalign(0.5)
        .build();
    let name =
        gtk::Label::builder().css_classes(["mj-greeter-name"]).justify(gtk::Justification::Center).wrap(true).build();
    let login =
        gtk::Label::builder().css_classes(["mj-caption"]).wrap(true).justify(gtk::Justification::Center).build();
    let switch = gtk::MenuButton::builder().label("Switch user").has_frame(false).css_classes(["mj-caption"]).build();
    let line = hbox(6);
    line.set_halign(gtk::Align::Center);
    line.append(&login);
    line.append(&switch);
    let root = vbox(4);
    root.append(&avatar);
    avatar.set_margin_bottom(8);
    root.append(&name);
    root.append(&line);
    (root, Identity { avatar, name, login, switch })
}

fn field() -> Field {
    let entry = gtk::Entry::builder()
        .visibility(false)
        .input_purpose(gtk::InputPurpose::Password)
        .placeholder_text("Password")
        .hexpand(true)
        .build();
    entry.update_property(&[gtk::accessible::Property::Label("Password")]);
    let spinner = gtk::Spinner::new();
    let submit_stack =
        gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).transition_duration(120).build();
    submit_stack.add_named(&IconView::new(Icon::Forward, 14).widget, Some("go"));
    submit_stack.add_named(&spinner, Some("busy"));
    let submit = gtk::Button::builder().child(&submit_stack).css_classes(["mj-primary"]).tooltip_text("Log in").build();
    submit.update_property(&[gtk::accessible::Property::Label("Log in")]);
    let root = hbox(4);
    root.add_css_class("mj-greeter-field");
    root.append(&entry);
    root.append(&submit);
    let prompt = label("", &["mj-caption"]);
    prompt.set_wrap(true);
    prompt.set_max_width_chars(34);
    prompt.set_visible(false);
    Field { root, prompt, entry, submit, submit_stack, spinner }
}

fn message() -> Message {
    let icon = IconView::new(Icon::Warning, 14).widget;
    icon.set_valign(gtk::Align::Start);
    icon.set_margin_top(1);
    let text = label("", &["mj-caption"]);
    text.set_wrap(true);
    text.set_max_width_chars(34);
    text.set_hexpand(true);
    let root = hbox(6);
    root.append(&icon);
    root.append(&text);
    root.set_visible(false);
    Message { root, icon: icon.upcast(), text }
}

fn power(host: &str) -> (gtk::Box, Power, [gtk::Button; 4]) {
    let suspend = icon_button(Icon::Sleep, "Suspend");
    let restart = icon_button(Icon::Restart, "Restart");
    let shutdown = icon_button(Icon::Power, "Shut down");
    let buttons = hbox(2);
    buttons.append(&suspend);
    buttons.append(&restart);
    buttons.append(&shutdown);

    let confirm_label = label("", &[]);
    confirm_label.set_margin_start(4);
    let cancel = gtk::Button::builder().label("Cancel").css_classes(["flat"]).build();
    let confirm = gtk::Button::builder().label("Restart").css_classes(["mj-primary"]).build();
    let confirm_row = hbox(6);
    confirm_row.append(&confirm_label);
    confirm_row.append(&cancel);
    confirm_row.append(&confirm);

    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .hhomogeneous(false)
        .interpolate_size(true)
        .build();
    stack.add_named(&buttons, Some("buttons"));
    stack.add_named(&confirm_row, Some("confirm"));

    let chip = hbox(2);
    chip.add_css_class("mj-greeter-chip");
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
    install_css();
    let state = opts.state_path.as_deref().map(GreeterState::load).unwrap_or_default();

    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&WallpaperView::new(&ctx.theme).widget));
    let fade = vbox(0);
    fade.add_css_class("mj-greeter-fade");
    fade.set_can_target(false);
    overlay.add_overlay(&fade);

    let clock = gtk::Label::builder().css_classes(["mj-greeter-clock"]).build();
    let date = gtk::Label::builder().css_classes(["mj-greeter-date"]).build();
    let time = vbox(2);
    time.set_valign(gtk::Align::Center);
    time.set_vexpand(true);
    time.append(&clock);
    time.append(&date);

    let (who, identity) = identity();
    let field = field();
    let message = message();
    let caps = hbox(6);
    caps.append(&IconView::new(Icon::Up, 14).widget);
    caps.append(&label("Caps Lock is on", &["mj-caption"]));
    caps.add_css_class("mj-accent-text");
    caps.set_visible(false);
    let layout_label = label("", &["mj-caption"]);
    let layout_row = hbox(6);
    layout_row.append(&IconView::new(Icon::Keyboard, 14).widget);
    layout_row.append(&layout_label);
    layout_row.set_visible(false);
    if let Some(keyboard) = gdk::Display::default().and_then(|d| d.default_seat()).and_then(|s| s.keyboard()) {
        caps.set_visible(keyboard.is_caps_locked());
        let c = caps.clone();
        keyboard.connect_caps_lock_state_notify(move |k| c.set_visible(k.is_caps_locked()));
        let row = layout_row.clone();
        let show = move |k: &gdk::Device| {
            let name = keyboard_layout(k);
            row.set_visible(name.is_some());
            layout_label.set_text(name.as_deref().unwrap_or_default());
        };
        show(&keyboard);
        let show = Rc::new(show);
        for prop in ["layout-names", "active-layout-index"] {
            if keyboard.find_property(prop).is_some() {
                let s = show.clone();
                keyboard.connect_notify_local(Some(prop), move |k, _| s(k));
            }
        }
    }

    let card = vbox(10);
    card.add_css_class("mj-panel");
    card.add_css_class("mj-greeter");
    card.set_width_request(320);
    card.set_hexpand(false);
    card.append(&who);
    let entry_group = vbox(6);
    entry_group.set_margin_top(10);
    entry_group.append(&field.prompt);
    entry_group.append(&field.root);
    card.append(&entry_group);
    card.append(&message.root);
    card.append(&caps);
    card.append(&layout_row);
    if let Some(hint) = &opts.hint {
        let hint = label(hint, &["mj-caption"]);
        hint.set_xalign(0.5);
        hint.set_wrap(true);
        hint.set_max_width_chars(34);
        card.append(&hint);
    }

    let session_label = label("", &[]);
    let session_row = hbox(6);
    session_row.append(&session_label);
    session_row.append(&IconView::new(Icon::ChevronDown, 12).widget);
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

    let (power_chip, power, [suspend, restart, shutdown, cancel]) = power(&hostname());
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
    starting_chip.append(&starting_spinner);
    starting_chip.append(&starting);
    starting_chip.set_halign(gtk::Align::Center);
    starting_chip.set_valign(gtk::Align::Center);
    let panel = gtk::Overlay::new();
    panel.set_child(Some(&card));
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
        ctx: ctx.clone(),
        backend: opts.backend,
        flow: RefCell::new(Flow::new()),
        users: opts.users,
        sessions: opts.sessions,
        state_path: opts.state_path,
        user: Cell::new(user),
        session: Cell::new(session),
        clock,
        date,
        card,
        starting_chip,
        starting,
        starting_spinner,
        identity,
        field,
        message,
        session_button,
        session_label,
        power,
        tick: RefCell::new(None),
        shake: RefCell::new(None),
        done: RefCell::new(Vec::new()),
    });
    inner.show_identity();
    inner.show_session();
    inner.set_busy(false);
    inner.empty_state();
    if let Some(notice) = &opts.notice {
        inner.set_message(notice, true);
    }
    inner.update_clock();

    let w = Rc::downgrade(&inner);
    let names: Vec<String> = inner.users.iter().map(|u| display_name(u).to_owned()).collect();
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
    inner.power.confirm.connect_clicked(on(&w, |i| {
        if let Some(action) = i.power.pending.take() {
            i.power(action);
        }
    }));

    let keys = gtk::EventControllerKey::new();
    let kw = w.clone();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key != gdk::Key::Escape {
            return glib::Propagation::Proceed;
        }
        if let Some(i) = kw.upgrade() {
            i.cancel();
        }
        glib::Propagation::Stop
    });
    overlay.add_controller(keys);

    overlay.connect_map(on(&w, |i| {
        i.update_clock();
        i.field.entry.grab_focus();
        let w = Rc::downgrade(i);
        let id = glib::timeout_add_local(Duration::from_secs(1), move || {
            let Some(i) = w.upgrade() else { return glib::ControlFlow::Break };
            i.update_clock();
            glib::ControlFlow::Continue
        });
        if let Some(old) = i.tick.replace(Some(id)) {
            old.remove();
        }
    }));
    overlay.connect_unmap(on(&w, |i| {
        if let Some(id) = i.tick.take() {
            id.remove();
        }
    }));

    Greeter { widget: overlay.upcast(), inner }
}
