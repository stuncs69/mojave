use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Once;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, glib};
use mojave_core::UiStyle;
use mojave_ui::theme::StyleLayers;
use mojave_ui::wallpaper::WallpaperView;
use mojave_ui::widgets::{console_text, current_style, follow_style, hbox, label, vbox};
use mojave_ui::{Ctx, Icon, IconView, ThemeController};

const CSS: &str = "
.mj-greeter-fade {
  background-image: linear-gradient(to bottom, alpha(@mj_bg, 0.6), alpha(@mj_bg, 0) 42%, alpha(@mj_bg, 0) 72%, alpha(@mj_bg, 0.55));
}
.mj-greeter-clock { font-size: 4.6em; font-weight: 200; letter-spacing: -0.02em; font-feature-settings: \"tnum\"; }
.mj-greeter-date { font-size: 1.15em; color: @mj_fg_muted; }
.mj-greeter {
  transition: opacity 160ms cubic-bezier(0.16, 1, 0.3, 1), transform 160ms cubic-bezier(0.16, 1, 0.3, 1);
}
.mj-greeter-body { padding: 26px 28px 22px; }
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

const LAYERS: StyleLayers = &[
    (UiStyle::Classic, include_str!("styles/classic.css")),
    (UiStyle::Soft, include_str!("styles/soft.css")),
    (UiStyle::Console, include_str!("styles/console.css")),
];

pub const LEAVE: Duration = Duration::from_millis(170);
const SHAKE: Duration = Duration::from_millis(360);

pub fn install_css(theme: &ThemeController) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Some(display) = gdk::Display::default() else { return };
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        theme.add_style_layers(LAYERS);
    });
}

pub fn hostname() -> String {
    let mut buf = [0u8; 256];
    if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
        return String::new();
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let full = String::from_utf8_lossy(&buf[..end]);
    full.split('.').next().unwrap_or_default().to_owned()
}

pub fn initial(name: &str) -> String {
    name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_default()
}

pub fn avatar() -> gtk::Label {
    let avatar = gtk::Label::builder()
        .css_classes(["mj-greeter-avatar"])
        .halign(gtk::Align::Center)
        .xalign(0.5)
        .yalign(0.5)
        .build();
    follow_style(&avatar, |a, s| a.set_visible(s != UiStyle::Console));
    avatar
}

pub fn name_label() -> gtk::Label {
    let name = gtk::Label::builder().css_classes(["mj-greeter-name"]).wrap(true).build();
    follow_style(&name, |n, s| {
        let console = s == UiStyle::Console;
        n.set_xalign(if console { 0.0 } else { 0.5 });
        n.set_justify(if console { gtk::Justification::Left } else { gtk::Justification::Center });
    });
    name
}

pub fn align_start_in_console(w: &impl IsA<gtk::Widget>) {
    follow_style(w, |w, s| w.set_halign(if s == UiStyle::Console { gtk::Align::Start } else { gtk::Align::Center }));
}

pub fn chip() -> gtk::Box {
    let chip = hbox(2);
    chip.add_css_class("mj-greeter-chip");
    chip
}

pub fn bracketed(text: &str) -> gtk::Box {
    let row = hbox(0);
    row.append(&console_text("[", &["mj-bracket"]));
    row.append(&console_text(text, &[]));
    row.append(&console_text("]", &["mj-bracket"]));
    row
}

pub fn keys(pairs: &[(&str, &str)]) -> gtk::Box {
    let row = hbox(16);
    row.add_css_class("mj-greeter-keys");
    for (key, what) in pairs {
        let pair = hbox(8);
        pair.append(&label(key, &["mj-greeter-key"]));
        pair.append(&label(what, &[]));
        row.append(&pair);
    }
    follow_style(&row, |r, s| r.set_visible(s == UiStyle::Console));
    row
}

pub fn backdrop(ctx: &Ctx) -> gtk::Overlay {
    install_css(&ctx.theme);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&WallpaperView::new(&ctx.theme).widget));
    let fade = vbox(0);
    fade.add_css_class("mj-greeter-fade");
    fade.set_can_target(false);
    overlay.add_overlay(&fade);
    overlay
}

pub struct Card {
    pub root: gtk::Box,
    pub body: gtk::Box,
    pub entry: gtk::Box,
}

impl Card {
    pub fn new(classic_title: String, console_title: String) -> Card {
        let title = label("", &["mj-greeter-title"]);
        follow_style(&title, move |t, s| match s {
            UiStyle::Classic => {
                t.set_text(&classic_title);
                t.set_visible(true);
            }
            UiStyle::Console => {
                t.set_text(&console_title);
                t.set_visible(true);
            }
            UiStyle::Modern | UiStyle::Soft => t.set_visible(false),
        });
        let body = vbox(10);
        body.add_css_class("mj-greeter-body");
        follow_style(&body, |b, s| {
            b.set_spacing(match s {
                UiStyle::Console => 2,
                UiStyle::Soft => 12,
                UiStyle::Modern | UiStyle::Classic => 10,
            })
        });
        let entry = vbox(6);
        follow_style(&entry, |e, s| {
            let (top, gap) = match s {
                UiStyle::Console => (6, 2),
                UiStyle::Soft => (14, 8),
                UiStyle::Modern | UiStyle::Classic => (10, 6),
            };
            e.set_margin_top(top);
            e.set_spacing(gap);
        });
        let root = vbox(0);
        root.add_css_class("mj-panel");
        root.add_css_class("mj-greeter");
        root.set_width_request(320);
        root.set_hexpand(false);
        root.append(&title);
        root.append(&body);
        Card { root, body, entry }
    }
}

pub struct Clock {
    pub root: gtk::Box,
}

impl Clock {
    pub fn new(ctx: &Ctx) -> Clock {
        let clock = gtk::Label::builder().css_classes(["mj-greeter-clock"]).build();
        let date = gtk::Label::builder().css_classes(["mj-greeter-date"]).build();
        let root = vbox(2);
        root.set_valign(gtk::Align::Center);
        root.set_vexpand(true);
        root.append(&clock);
        root.append(&date);
        let show = Rc::new({
            let ctx = ctx.clone();
            move || {
                let now = ctx.clock.now();
                clock.set_text(&now.clock(false));
                date.set_text(&now.long_date());
            }
        });
        show();
        let tick: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
        let (s, t) = (show.clone(), tick.clone());
        root.connect_map(move |_| {
            s();
            let s = s.clone();
            let id = glib::timeout_add_local(Duration::from_secs(1), move || {
                s();
                glib::ControlFlow::Continue
            });
            if let Some(old) = t.replace(Some(id)) {
                old.remove();
            }
        });
        root.connect_unmap(move |_| {
            if let Some(id) = tick.take() {
                id.remove();
            }
        });
        Clock { root }
    }
}

pub struct Field {
    pub root: gtk::Box,
    pub prompt: gtk::Label,
    pub entry: gtk::Entry,
    pub submit: gtk::Button,
    lead: gtk::Label,
    submit_stack: gtk::Stack,
    spinner: gtk::Spinner,
    shake: Rc<RefCell<Option<glib::SourceId>>>,
}

impl Field {
    pub fn new(action: &str) -> Field {
        let entry = gtk::Entry::builder()
            .visibility(false)
            .input_purpose(gtk::InputPurpose::Password)
            .placeholder_text("Password")
            .hexpand(true)
            .build();
        entry.update_property(&[gtk::accessible::Property::Label("Password")]);
        follow_style(&entry, |e, s| {
            if s == UiStyle::Console {
                e.set_invisible_char(Some('*'));
            } else {
                e.unset_invisible_char();
            }
        });
        let lead = console_text("password:", &["mj-greeter-lead"]);

        let go = hbox(0);
        go.set_halign(gtk::Align::Center);
        go.append(&IconView::decorative(Icon::Forward, 14).widget);
        go.append(&bracketed(&action.to_lowercase()));
        let spinner = gtk::Spinner::new();
        follow_style(&spinner, |w, s| w.set_visible(s != UiStyle::Console));
        let busy = hbox(0);
        busy.set_halign(gtk::Align::Center);
        busy.append(&spinner);
        busy.append(&bracketed("wait"));
        let submit_stack =
            gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).transition_duration(120).build();
        follow_style(&submit_stack, |st, s| st.set_transition_duration(if s.metrics().motion { 120 } else { 0 }));
        submit_stack.add_named(&go, Some("go"));
        submit_stack.add_named(&busy, Some("busy"));
        let submit = gtk::Button::builder().child(&submit_stack).css_classes(["mj-primary"]).build();
        submit.update_property(&[gtk::accessible::Property::Label(action)]);
        let root = hbox(4);
        root.add_css_class("mj-greeter-field");
        root.append(&lead);
        root.append(&entry);
        root.append(&submit);
        follow_style(&root, |r, s| r.set_spacing(if s == UiStyle::Console { 8 } else { 4 }));
        let prompt = label("", &["mj-caption"]);
        prompt.set_wrap(true);
        prompt.set_max_width_chars(34);
        prompt.set_visible(false);
        Field { root, prompt, entry, submit, lead, submit_stack, spinner, shake: Rc::default() }
    }

    pub fn set_prompt(&self, text: &str, secret: bool) {
        let prompt = text.trim().trim_end_matches(':').trim();
        let standard = prompt.is_empty() || prompt.eq_ignore_ascii_case("password");
        self.prompt.set_text(text.trim());
        self.prompt.set_visible(!standard);
        self.entry.set_placeholder_text(Some(if standard { "Password" } else { prompt }));
        self.lead.set_text(if standard { "password:" } else { ">" });
        self.entry.set_visibility(!secret);
    }

    pub fn show_busy(&self, busy: bool) {
        self.spinner.set_spinning(busy);
        self.submit_stack.set_visible_child_name(if busy { "busy" } else { "go" });
    }

    pub fn shake(&self) {
        if !current_style().metrics().motion {
            return;
        }
        if let Some(old) = self.shake.take() {
            old.remove();
        }
        self.root.remove_css_class("mj-shake");
        self.root.add_css_class("mj-shake");
        let (root, slot) = (self.root.downgrade(), self.shake.clone());
        let id = glib::timeout_add_local_once(SHAKE, move || {
            slot.take();
            if let Some(root) = root.upgrade() {
                root.remove_css_class("mj-shake");
            }
        });
        self.shake.replace(Some(id));
    }
}

pub struct Message {
    pub root: gtk::Box,
    icon: gtk::Widget,
    text: gtk::Label,
}

impl Message {
    pub fn new() -> Message {
        let icon = IconView::new(Icon::Warning, 14).widget;
        icon.set_valign(gtk::Align::Start);
        icon.set_margin_top(1);
        let text = label("", &["mj-caption"]);
        text.set_wrap(true);
        text.set_max_width_chars(34);
        text.set_hexpand(true);
        let root = hbox(6);
        root.add_css_class("mj-greeter-message");
        root.append(&icon);
        root.append(&text);
        root.set_visible(false);
        let i = icon.clone();
        follow_style(&root, move |r, s| i.set_visible(r.has_css_class("mj-greeter-error") && s != UiStyle::Console));
        Message { root, icon: icon.upcast(), text }
    }

    pub fn set(&self, text: &str, error: bool) {
        self.text.set_text(text);
        self.root.set_visible(!text.is_empty());
        for class in ["mj-accent-text", "mj-greeter-error"] {
            if error {
                self.root.add_css_class(class);
            } else {
                self.root.remove_css_class(class);
            }
        }
        self.icon.set_visible(error && current_style() != UiStyle::Console);
    }
}

fn keyboard_layout(k: &gdk::Device) -> Option<String> {
    if k.find_property("layout-names").is_none() || k.find_property("active-layout-index").is_none() {
        return None;
    }
    let names = k.property::<glib::StrV>("layout-names");
    let index = usize::try_from(k.property::<i32>("active-layout-index")).ok()?;
    names.get(index).map(|n| n.to_string()).filter(|n| !n.is_empty())
}

pub fn keyboard_status() -> [gtk::Box; 2] {
    let caps = hbox(6);
    caps.append(&IconView::decorative(Icon::Up, 14).widget);
    caps.append(&label("Caps Lock is on", &["mj-caption"]));
    caps.add_css_class("mj-accent-text");
    caps.set_visible(false);
    let layout_label = label("", &["mj-caption"]);
    let layout_row = hbox(6);
    layout_row.append(&IconView::decorative(Icon::Keyboard, 14).widget);
    layout_row.append(&layout_label);
    layout_row.set_visible(false);
    let rows = [caps.clone(), layout_row.clone()];
    let Some(keyboard) = gdk::Display::default().and_then(|d| d.default_seat()).and_then(|s| s.keyboard()) else {
        return rows;
    };
    caps.set_visible(keyboard.is_caps_locked());
    keyboard.connect_caps_lock_state_notify(move |k| caps.set_visible(k.is_caps_locked()));
    let show = Rc::new(move |k: &gdk::Device| {
        let name = keyboard_layout(k);
        layout_row.set_visible(name.is_some());
        layout_label.set_text(name.as_deref().unwrap_or_default());
    });
    show(&keyboard);
    for prop in ["layout-names", "active-layout-index"] {
        if keyboard.find_property(prop).is_some() {
            let s = show.clone();
            keyboard.connect_notify_local(Some(prop), move |k, _| s(k));
        }
    }
    rows
}
