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
use mojave_ui::widgets::{caption, hbox, icon_button, label, section, vbox};
use mojave_ui::{Ctx, Icon};

use crate::backend::Backend;
use crate::flow::{Effect, Flow};
use crate::state::GreeterState;
use crate::users::User;

const CSS: &str = "
.mj-greeter { padding: 22px 24px; }
.mj-greeter-power { background-color: @mj_surface; border: 1px solid @mj_border; border-radius: 6px; padding: 4px; }
";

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
}

struct Inner {
    ctx: Ctx,
    backend: Rc<dyn Backend>,
    flow: RefCell<Flow>,
    users: Vec<User>,
    sessions: Vec<SessionEntry>,
    state_path: Option<PathBuf>,
    clock: gtk::Label,
    date: gtk::Label,
    user_drop: gtk::DropDown,
    session_drop: gtk::DropDown,
    entry: gtk::Entry,
    prompt: gtk::Label,
    message: gtk::Label,
    login: gtk::Button,
    power: gtk::Stack,
    confirm_label: gtk::Label,
    confirm_button: gtk::Button,
    pending_power: Cell<Option<PowerAction>>,
    tick: RefCell<Option<glib::SourceId>>,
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
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

fn user_label(u: &User) -> String {
    match &u.full_name {
        Some(full) => format!("{full} ({})", u.name),
        None => u.name.clone(),
    }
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
        self.entry.set_sensitive(users);
        self.user_drop.set_sensitive(users);
        self.session_drop.set_sensitive(!busy && self.has_sessions());
        self.login.set_sensitive(users && self.has_sessions());
    }

    fn set_message(&self, text: &str, error: bool) {
        self.message.set_text(text);
        self.message.set_visible(!text.is_empty());
        if error {
            self.message.add_css_class("mj-accent-text");
        } else {
            self.message.remove_css_class("mj-accent-text");
        }
    }

    fn update_clock(&self) {
        let now = self.ctx.clock.now();
        self.clock.set_text(&now.clock(false));
        let host = hostname();
        let date = now.short_date();
        self.date.set_text(&if host.is_empty() { date } else { format!("{date} · {host}") });
    }

    fn selected_user(&self) -> Option<&User> {
        self.users.get(self.user_drop.selected() as usize)
    }

    fn selected_session(&self) -> Option<&SessionEntry> {
        self.sessions.get(self.session_drop.selected() as usize)
    }

    fn empty_state(&self) {
        if !self.has_users() {
            self.set_message("No user accounts found.", true);
        } else if !self.has_sessions() {
            let dirs: Vec<String> = desktop_entry::session_dirs().iter().map(|d| d.display().to_string()).collect();
            self.set_message(&format!("No sessions found in {}.", dirs.join(", ")), true);
        }
    }

    fn reset(self: &Rc<Self>) {
        if !self.flow.borrow().is_idle() {
            let effects = self.flow.borrow_mut().cancel();
            self.apply(effects);
        }
        self.set_message("", false);
        self.empty_state();
        self.entry.set_text("");
        self.prompt.set_text("Password");
        self.entry.set_visibility(false);
        self.set_busy(false);
        self.power.set_visible_child_name("buttons");
        self.entry.grab_focus();
    }

    fn activate(self: &Rc<Self>) {
        let text = self.entry.text().to_string();
        self.entry.set_text("");
        let effects = if self.flow.borrow().is_idle() {
            let (Some(user), Some(session)) = (self.selected_user(), self.selected_session()) else { return };
            let cmd = vec!["/bin/sh".into(), "-c".into(), session.exec.clone()];
            let env =
                vec![format!("XDG_SESSION_DESKTOP={}", session.id), format!("XDG_CURRENT_DESKTOP={}", session.name)];
            let user = user.name.clone();
            self.flow.borrow_mut().submit(&user, text, cmd, env)
        } else {
            self.flow.borrow_mut().answer(text)
        };
        self.apply(effects);
    }

    fn cancel(self: &Rc<Self>) {
        self.power.set_visible_child_name("buttons");
        let effects = self.flow.borrow_mut().cancel();
        self.apply(effects);
    }

    fn apply(self: &Rc<Self>, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Send(req) => self.send(req),
                Effect::ShowPrompt { secret, text } => {
                    self.prompt.set_text(&text);
                    self.entry.set_visibility(!secret);
                    self.entry.grab_focus();
                }
                Effect::Message { text, error } => self.set_message(&text, error),
                Effect::ClearInput => self.entry.set_text(""),
                Effect::Busy(b) => {
                    self.set_busy(b);
                    if !b {
                        self.entry.grab_focus();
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

    fn finish(&self) {
        if let Some(path) = &self.state_path {
            let state = GreeterState {
                last_user: self.selected_user().map(|u| u.name.clone()),
                last_session: self.selected_session().map(|s| s.id.clone()),
            };
            if let Err(e) = state.save(path) {
                eprintln!("mojave-greet: saving {}: {e}", path.display());
            }
        }
        for f in self.done.borrow().iter() {
            f();
        }
    }

    fn power(self: &Rc<Self>, action: PowerAction) {
        self.power.set_visible_child_name("buttons");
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
        self.pending_power.set(Some(action));
        self.confirm_label.set_text(&format!("{verb} now?"));
        self.confirm_button.set_label(verb);
        self.power.set_visible_child_name("confirm");
    }
}

fn power_row() -> (gtk::Stack, gtk::Button, gtk::Button, gtk::Button, gtk::Label, gtk::Button, gtk::Button) {
    let suspend = icon_button(Icon::Sleep, "Suspend");
    let restart = icon_button(Icon::Restart, "Restart");
    let shutdown = icon_button(Icon::Power, "Shut down");
    let buttons = hbox(4);
    buttons.append(&suspend);
    buttons.append(&restart);
    buttons.append(&shutdown);

    let confirm_label = label("", &[]);
    confirm_label.set_margin_start(6);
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
        .halign(gtk::Align::End)
        .valign(gtk::Align::End)
        .margin_end(16)
        .margin_bottom(16)
        .css_classes(["mj-greeter-power"])
        .build();
    stack.add_named(&buttons, Some("buttons"));
    stack.add_named(&confirm_row, Some("confirm"));
    (stack, suspend, restart, shutdown, confirm_label, cancel, confirm)
}

pub fn build(ctx: &Ctx, opts: GreeterOptions) -> Greeter {
    install_css();
    let state = opts.state_path.as_deref().map(GreeterState::load).unwrap_or_default();

    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&WallpaperView::new(&ctx.theme).widget));

    let panel = vbox(10);
    panel.add_css_class("mj-panel");
    panel.add_css_class("mj-greeter");
    panel.set_width_request(340);
    panel.set_halign(gtk::Align::Center);
    panel.set_valign(gtk::Align::Center);

    let clock = label("", &["mj-big", "mj-num"]);
    let date = caption("");
    panel.append(&clock);
    panel.append(&date);
    panel.append(&section("User"));

    let names: Vec<String> = opts.users.iter().map(user_label).collect();
    let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let user_drop = gtk::DropDown::from_strings(&name_refs);
    user_drop.update_property(&[gtk::accessible::Property::Label("User")]);
    panel.append(&user_drop);

    let prompt = caption("Password");
    panel.append(&prompt);
    let entry = gtk::Entry::builder().visibility(false).input_purpose(gtk::InputPurpose::Password).build();
    entry.update_property(&[gtk::accessible::Property::Label("Password")]);
    panel.append(&entry);

    let caps = label("Caps Lock is on", &["mj-caption", "mj-accent-text"]);
    caps.set_visible(false);
    panel.append(&caps);
    if let Some(keyboard) = gdk::Display::default().and_then(|d| d.default_seat()).and_then(|s| s.keyboard()) {
        caps.set_visible(keyboard.is_caps_locked());
        let c = caps.clone();
        keyboard.connect_caps_lock_state_notify(move |k| c.set_visible(k.is_caps_locked()));
    }

    let message = caption("");
    message.set_visible(false);
    panel.append(&message);

    let session_names: Vec<&str> = opts.sessions.iter().map(|s| s.name.as_str()).collect();
    let session_drop = gtk::DropDown::from_strings(&session_names);
    session_drop.set_hexpand(true);
    session_drop.update_property(&[gtk::accessible::Property::Label("Session")]);
    let login = gtk::Button::builder().label("Log in").css_classes(["mj-primary"]).build();
    let row = hbox(8);
    row.append(&session_drop);
    row.append(&login);
    panel.append(&row);

    if let Some(hint) = &opts.hint {
        panel.append(&label(hint, &["mj-caption", "mj-faint"]));
    }
    overlay.add_overlay(&panel);

    let (power, suspend, restart, shutdown, confirm_label, cancel, confirm_button) = power_row();
    overlay.add_overlay(&power);

    if let Some(i) = state.last_user.as_ref().and_then(|u| opts.users.iter().position(|x| &x.name == u)) {
        user_drop.set_selected(i as u32);
    }
    let session_index = state
        .last_session
        .as_ref()
        .and_then(|s| opts.sessions.iter().position(|x| &x.id == s))
        .or_else(|| opts.sessions.iter().position(|x| x.id == "mojave"));
    if let Some(i) = session_index {
        session_drop.set_selected(i as u32);
    }

    let inner = Rc::new(Inner {
        ctx: ctx.clone(),
        backend: opts.backend,
        flow: RefCell::new(Flow::new()),
        users: opts.users,
        sessions: opts.sessions,
        state_path: opts.state_path,
        clock,
        date,
        user_drop,
        session_drop,
        entry,
        prompt,
        message,
        login,
        power,
        confirm_label,
        confirm_button,
        pending_power: Cell::new(None),
        tick: RefCell::new(None),
        done: RefCell::new(Vec::new()),
    });
    inner.set_busy(false);
    inner.empty_state();
    inner.update_clock();

    let w = Rc::downgrade(&inner);
    inner.entry.connect_activate(move |_| {
        if let Some(i) = w.upgrade() {
            i.activate();
        }
    });
    let w = Rc::downgrade(&inner);
    inner.login.connect_clicked(move |_| {
        if let Some(i) = w.upgrade() {
            i.activate();
        }
    });

    let keys = gtk::EventControllerKey::new();
    let w = Rc::downgrade(&inner);
    keys.connect_key_pressed(move |_, key, _, _| {
        if key != gdk::Key::Escape {
            return glib::Propagation::Proceed;
        }
        if let Some(i) = w.upgrade() {
            i.cancel();
        }
        glib::Propagation::Stop
    });
    overlay.add_controller(keys);

    let w = Rc::downgrade(&inner);
    suspend.connect_clicked(move |_| {
        if let Some(i) = w.upgrade() {
            i.power(PowerAction::Suspend);
        }
    });
    let w = Rc::downgrade(&inner);
    restart.connect_clicked(move |_| {
        if let Some(i) = w.upgrade() {
            i.confirm_power(PowerAction::Reboot);
        }
    });
    let w = Rc::downgrade(&inner);
    shutdown.connect_clicked(move |_| {
        if let Some(i) = w.upgrade() {
            i.confirm_power(PowerAction::Poweroff);
        }
    });
    let w = Rc::downgrade(&inner);
    cancel.connect_clicked(move |_| {
        if let Some(i) = w.upgrade() {
            i.pending_power.set(None);
            i.power.set_visible_child_name("buttons");
        }
    });
    let w = Rc::downgrade(&inner);
    inner.confirm_button.connect_clicked(move |_| {
        if let Some(i) = w.upgrade()
            && let Some(action) = i.pending_power.take()
        {
            i.power(action);
        }
    });

    let w = Rc::downgrade(&inner);
    overlay.connect_map(move |_| {
        let Some(i) = w.upgrade() else { return };
        i.update_clock();
        i.entry.grab_focus();
        let w = Rc::downgrade(&i);
        let id = glib::timeout_add_local(Duration::from_secs(1), move || {
            let Some(i) = w.upgrade() else { return glib::ControlFlow::Break };
            i.update_clock();
            glib::ControlFlow::Continue
        });
        if let Some(old) = i.tick.replace(Some(id)) {
            old.remove();
        }
    });
    let w = Rc::downgrade(&inner);
    overlay.connect_unmap(move |_| {
        if let Some(i) = w.upgrade()
            && let Some(id) = i.tick.take()
        {
            id.remove();
        }
    });

    Greeter { widget: overlay.upcast(), inner }
}
