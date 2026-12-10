mod rank;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Once;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use mojave_core::UiStyle;
use mojave_core::config::Action;
use mojave_core::paths;
use mojave_core::phase::{AppearanceMode, Phase};
use mojave_core::system::AppEntry;
use mojave_platform::clock::unix_now;
use mojave_ui::standalone::AppSpec;
use mojave_ui::theme::StyleLayers;
use mojave_ui::widgets::{self, empty_state, hbox, kbd, label, vbox};
use mojave_ui::{Ctx, Icon, IconView};

use rank::{Candidate, Field, History, Hit, rank};

pub const APP: AppSpec =
    AppSpec { name: "mojave-launcher", id: "org.mojave.Launcher", title: "Launcher", width: 560, height: 380 };

const APPS_MAX_AGE: Duration = Duration::from_secs(60);

const CSS: &str = "
.mj-launcher-search { min-height: 40px; padding: 0 12px; border-bottom: 1px solid @mj_border; }
.mj-launcher-search > .mj-icon { color: @mj_fg_muted; }
window.mojave .mj-launcher-search entry,
window.mojave .mj-launcher-search entry:focus-within {
  min-height: 38px;
  padding: 0;
  border: none;
  background-color: transparent;
  font-size: 1.1em;
}
window.mojave .mj-launcher-list { padding: 4px; }
window.mojave .mj-launcher-list > row { min-height: 30px; padding: 0 8px; border-radius: 4px; }
window.mojave .mj-launcher-list > row:selected .mj-icon { color: @mj_accent; }
.mj-launcher-list .mj-icon { color: @mj_fg_muted; }
";
const LAYERS: StyleLayers = &[
    (UiStyle::Classic, include_str!("styles/classic.css")),
    (UiStyle::Soft, include_str!("styles/soft.css")),
    (UiStyle::Console, include_str!("styles/console.css")),
];

fn install_css(ctx: &Ctx) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Some(display) = gdk::Display::default() else { return };
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        ctx.theme.add_style_layers(LAYERS);
    });
}

#[derive(Clone)]
enum Target {
    Action(Action),
    Mode(AppearanceMode),
    App(Box<AppEntry>),
}

#[derive(Clone)]
struct Item {
    key: Candidate,
    detail: Option<String>,
    detail_is_generic: bool,
    icon: Icon,
    target: Target,
}

fn builtins() -> Vec<Item> {
    let action = |id: &str, name: &str, generic: &str, keywords: &[&str], icon, action| Item {
        key: Candidate {
            id: format!("mojave:{id}"),
            name: name.into(),
            generic: Some(generic.into()),
            keywords: keywords.iter().map(|k| (*k).into()).collect(),
            builtin: true,
        },
        detail: Some(generic.into()),
        detail_is_generic: true,
        icon,
        target: Target::Action(action),
    };
    let mode = |mode: AppearanceMode, name: &str, generic: String, icon| Item {
        key: Candidate {
            id: format!("mojave:appearance:{}", mode.id()),
            name: name.into(),
            generic: Some(generic.clone()),
            keywords: ["appearance", "theme", "mode", "phase"].map(String::from).to_vec(),
            builtin: true,
        },
        detail: Some(generic),
        detail_is_generic: true,
        icon,
        target: Target::Mode(mode),
    };
    let mut items = vec![
        action("files", "Files", "File manager", &["browse", "folder", "directory"], Icon::Folder, Action::Files),
        action(
            "monitor",
            "Monitor",
            "System monitor",
            &["cpu", "memory", "processes", "top", "tasks"],
            Icon::Monitor,
            Action::Monitor,
        ),
        action(
            "settings",
            "Settings",
            "Desktop preferences",
            &["preferences", "config", "options"],
            Icon::Gear,
            Action::Settings,
        ),
        action(
            "terminal",
            "Terminal",
            "Terminal emulator",
            &["shell", "console", "command"],
            Icon::Terminal,
            Action::Terminal,
        ),
        action(
            "control-center",
            "Control center",
            "Audio, network, power",
            &["volume", "wifi", "brightness", "battery", "quick settings"],
            Icon::Sliders,
            Action::ControlCenter,
        ),
        action(
            "notifications",
            "Notifications",
            "Notification history",
            &["alerts", "messages", "dnd"],
            Icon::Bell,
            Action::Notifications,
        ),
        action(
            "shortcuts",
            "Keyboard shortcuts",
            "Every key chord at a glance",
            &["keys", "keybindings", "hotkeys", "chords", "cheatsheet", "help"],
            Icon::Keyboard,
            Action::Shortcuts,
        ),
        action(
            "switch-window",
            "Switch windows",
            "Pick an open window on any workspace",
            &["windows", "alt tab", "switcher", "focus"],
            Icon::Tiles,
            Action::SwitchWindow,
        ),
        mode(AppearanceMode::Adaptive, "Adaptive", "Appearance: follow the time of day".into(), Icon::Adaptive),
    ];
    items.extend(
        Phase::ALL.map(|p| {
            mode(AppearanceMode::Fixed(p), p.label(), format!("Appearance: pin {}", p.id()), Icon::for_phase(p))
        }),
    );
    items
}

fn app_item(app: AppEntry) -> Item {
    let detail = app.generic_name.clone().or_else(|| app.comment.clone());
    Item {
        key: Candidate {
            id: app.id.clone(),
            name: app.name.clone(),
            generic: app.generic_name.clone(),
            keywords: app.keywords.clone(),
            builtin: false,
        },
        detail_is_generic: app.generic_name.is_some(),
        detail,
        icon: Icon::Apps,
        target: Target::App(Box::new(app)),
    }
}

fn highlight(text: &str, positions: &[usize]) -> String {
    let mut out = String::with_capacity(text.len() + positions.len() * 7);
    let mut run = String::new();
    let mut bold = false;
    let mut next = positions.iter().peekable();
    let flush = |out: &mut String, run: &mut String, bold: bool| {
        if run.is_empty() {
            return;
        }
        let escaped = glib::markup_escape_text(run);
        if bold {
            out.push_str("<b>");
            out.push_str(&escaped);
            out.push_str("</b>");
        } else {
            out.push_str(&escaped);
        }
        run.clear();
    };
    for (i, c) in text.chars().enumerate() {
        let hit = next.next_if_eq(&&i).is_some();
        if hit != bold {
            flush(&mut out, &mut run, bold);
            bold = hit;
        }
        run.push(c);
    }
    flush(&mut out, &mut run, bold);
    out
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max { s.to_owned() } else { s.chars().take(max - 1).chain(['…']).collect() }
}

pub struct Launcher {
    pub widget: gtk::Widget,
    inner: Rc<Inner>,
}

struct Inner {
    ctx: Ctx,
    entry: gtk::Entry,
    list: gtk::ListBox,
    scroller: gtk::ScrolledWindow,
    stack: gtk::Stack,
    status: gtk::Label,
    items: RefCell<Vec<Item>>,
    builtin_count: usize,
    shown: RefCell<Vec<usize>>,
    hints: RefCell<Vec<gtk::Label>>,
    history: RefCell<History>,
    history_path: PathBuf,
    apps_loaded: Cell<Option<Instant>>,
    loading: Cell<bool>,
    busy: Cell<bool>,
    error: RefCell<Option<String>>,
    done: RefCell<Vec<Rc<dyn Fn()>>>,
}

pub fn build(ctx: &Ctx) -> Launcher {
    install_css(ctx);

    let entry = gtk::Entry::builder().placeholder_text("Search apps and actions").hexpand(true).build();
    entry.update_property(&[gtk::accessible::Property::Label("Search apps and actions")]);
    let search = hbox(8);
    search.add_css_class("mj-launcher-search");
    search.append(&IconView::decorative(Icon::Search, 14).widget);
    search.append(&widgets::console_text(">", &["mj-launcher-prompt"]));
    search.append(&entry);

    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Single).can_focus(false).build();
    list.add_css_class("mj-launcher-list");
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .vexpand(true)
        .child(&list)
        .build();
    let stack = gtk::Stack::builder().vhomogeneous(false).vexpand(true).build();
    stack.add_named(&scroller, Some("list"));

    let status = label("", &[]);
    status.set_hexpand(true);
    status.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let footer = hbox(8);
    footer.add_css_class("mj-statusline");
    footer.append(&status);
    footer.append(&widgets::console_text("↑↓ move  ↵ open  esc close", &[]));

    let root = vbox(0);
    root.add_css_class("mj-panel");
    root.add_css_class("mj-launcher");
    root.set_overflow(gtk::Overflow::Hidden);
    root.set_hexpand(true);
    root.set_vexpand(true);
    root.append(&search);
    root.append(&stack);
    root.append(&footer);

    let items = builtins();
    let inner = Rc::new(Inner {
        ctx: ctx.clone(),
        builtin_count: items.len(),
        items: RefCell::new(items),
        entry,
        list,
        scroller,
        stack,
        status,
        shown: RefCell::default(),
        hints: RefCell::default(),
        history_path: paths::state_dir().join("launcher.toml"),
        history: RefCell::default(),
        apps_loaded: Cell::new(None),
        loading: Cell::new(false),
        busy: Cell::new(false),
        error: RefCell::new(None),
        done: RefCell::default(),
    });
    *inner.history.borrow_mut() = History::load(&inner.history_path);
    inner.connect_signals();
    inner.load_apps();
    inner.refilter();
    Launcher { widget: root.upcast(), inner }
}

impl Launcher {
    pub fn reset_and_focus(&self) {
        let inner = &self.inner;
        *inner.error.borrow_mut() = None;
        *inner.history.borrow_mut() = History::load(&inner.history_path);
        if inner.apps_loaded.get().is_some_and(|t| t.elapsed() >= APPS_MAX_AGE) {
            inner.load_apps();
        }
        if inner.entry.text().is_empty() {
            inner.refilter();
        } else {
            inner.entry.set_text("");
        }
        inner.entry.grab_focus();
    }

    pub fn set_query(&self, query: &str) {
        self.inner.entry.set_text(query);
        self.inner.entry.set_position(-1);
    }

    pub fn connect_done(&self, f: impl Fn() + 'static) {
        self.inner.done.borrow_mut().push(Rc::new(f));
    }
}

impl Inner {
    fn connect_signals(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.entry.connect_changed(move |_| {
            if let Some(this) = weak.upgrade() {
                *this.error.borrow_mut() = None;
                this.refilter();
            }
        });

        let weak = Rc::downgrade(self);
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(this) = weak.upgrade() else { return glib::Propagation::Proceed };
            let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
            match key {
                gdk::Key::Up | gdk::Key::KP_Up | gdk::Key::ISO_Left_Tab => this.step(-1),
                gdk::Key::Down | gdk::Key::KP_Down | gdk::Key::Tab => this.step(1),
                gdk::Key::p if ctrl => this.step(-1),
                gdk::Key::n if ctrl => this.step(1),
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                    if let Some(row) = this.list.selected_row() {
                        this.activate(row.index());
                    }
                }
                gdk::Key::Escape => this.emit_done(),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.entry.add_controller(keys);

        let weak = Rc::downgrade(self);
        self.list.connect_row_activated(move |_, row| {
            if let Some(this) = weak.upgrade() {
                this.activate(row.index());
            }
        });

        let weak = Rc::downgrade(self);
        self.list.connect_row_selected(move |_, row| {
            let Some(this) = weak.upgrade() else { return };
            let selected = row.map(|r| r.index() as usize);
            for (i, hint) in this.hints.borrow().iter().enumerate() {
                hint.set_visible(selected == Some(i));
            }
        });
    }

    fn load_apps(self: &Rc<Self>) {
        if self.loading.replace(true) {
            return;
        }
        self.update_status(0);
        let apps = self.ctx.platform.apps.clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || apps.applications()).await;
            let Some(this) = weak.upgrade() else { return };
            this.loading.set(false);
            match result {
                Ok(apps) => {
                    let mut items = this.items.borrow_mut();
                    items.truncate(this.builtin_count);
                    items.extend(apps.into_iter().map(app_item));
                    drop(items);
                    this.apps_loaded.set(Some(Instant::now()));
                }
                Err(_) => *this.error.borrow_mut() = Some("Reading installed applications failed".into()),
            }
            this.refilter();
        });
    }

    fn refilter(&self) {
        let query = self.entry.text();
        let limit = self.ctx.config.get().launcher.max_results.max(1) as usize;
        let items = self.items.borrow();
        let (hits, total) = rank(&query, items.iter().map(|i| &i.key), &self.history.borrow(), unix_now(), limit);

        self.list.remove_all();
        let mut hints = Vec::with_capacity(hits.len());
        for hit in &hits {
            let (row, hint) = result_row(&items[hit.index], hit);
            self.list.append(&row);
            hints.push(hint);
        }
        *self.hints.borrow_mut() = hints;
        *self.shown.borrow_mut() = hits.iter().map(|h| h.index).collect();
        drop(items);

        if hits.is_empty() {
            if let Some(old) = self.stack.child_by_name("empty") {
                self.stack.remove(&old);
            }
            let hint = if self.loading.get() {
                "Applications are still loading."
            } else {
                "Matching uses names, kinds and keywords. Try fewer letters."
            };
            let empty = empty_state(Icon::Search, &format!("No match for “{}”", clip(query.trim(), 32)), hint);
            self.stack.add_named(&empty, Some("empty"));
            self.stack.set_visible_child_name("empty");
        } else {
            self.stack.set_visible_child_name("list");
            self.select(0);
        }
        self.update_status(total);
    }

    fn update_status(&self, matches: usize) {
        let text = if let Some(e) = self.error.borrow().as_ref() {
            e.clone()
        } else if !self.entry.text().trim().is_empty() {
            match matches {
                1 => "1 match".into(),
                n => format!("{n} matches"),
            }
        } else if self.loading.get() && self.apps_loaded.get().is_none() {
            "Reading installed applications…".into()
        } else {
            match self.items.borrow().len() - self.builtin_count {
                1 => "1 application".into(),
                n => format!("{n} applications"),
            }
        };
        self.status.set_text(&text);
    }

    fn select(&self, index: usize) {
        let Some(row) = self.list.row_at_index(index as i32) else { return };
        self.list.select_row(Some(&row));
        if let Some(b) = row.compute_bounds(&self.list) {
            let top = f64::from(b.y());
            self.scroller.vadjustment().clamp_page(top, top + f64::from(b.height()));
        }
    }

    fn step(&self, delta: i32) {
        let n = self.shown.borrow().len() as i32;
        if n == 0 {
            return;
        }
        let current = self.list.selected_row().map_or(0, |r| r.index());
        self.select((current + delta).clamp(0, n - 1) as usize);
    }

    fn activate(self: &Rc<Self>, row: i32) {
        let Some(&index) = self.shown.borrow().get(row as usize) else { return };
        let item = self.items.borrow()[index].clone();
        match item.target {
            Target::Action(action) => {
                self.ctx.perform(action);
                self.finish(&item.key.id);
            }
            Target::Mode(mode) => {
                self.ctx.config.update(|c| c.appearance.mode = mode);
                self.finish(&item.key.id);
            }
            Target::App(app) => {
                if self.busy.replace(true) {
                    return;
                }
                self.status.set_text(&format!("Opening {}…", app.name));
                let apps = self.ctx.platform.apps.clone();
                let weak = Rc::downgrade(self);
                glib::spawn_future_local(async move {
                    let name = app.name.clone();
                    let result = gio::spawn_blocking(move || apps.launch(&app).map_err(|e| e.to_string()))
                        .await
                        .unwrap_or_else(|_| Err("the launch thread panicked".into()));
                    let Some(this) = weak.upgrade() else { return };
                    this.busy.set(false);
                    match result {
                        Ok(()) => this.finish(&item.key.id),
                        Err(e) => {
                            let summary = format!("Could not open {name}");
                            this.ctx.notify("Launcher", &summary, &e, Some("warning"));
                            *this.error.borrow_mut() = Some(format!("{summary}: {e}"));
                            this.update_status(this.shown.borrow().len());
                        }
                    }
                });
            }
        }
    }

    fn finish(&self, id: &str) {
        let mut history = self.history.borrow_mut();
        history.record(id, unix_now());
        if let Err(e) = history.save(&self.history_path) {
            let path = self.history_path.display();
            self.ctx.notify("Launcher", "Launch history not saved", &format!("{path}: {e}"), Some("warning"));
        }
        drop(history);
        self.emit_done();
    }

    fn emit_done(&self) {
        let callbacks: Vec<_> = self.done.borrow().clone();
        for f in callbacks {
            f();
        }
    }
}

fn result_row(item: &Item, hit: &Hit) -> (gtk::ListBoxRow, gtk::Label) {
    let row_box = hbox(8);
    row_box.append(&IconView::decorative(item.icon, 14).widget);

    let name = gtk::Label::new(None);
    name.set_xalign(0.0);
    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let name_positions = if hit.field == Field::Name { hit.positions.as_slice() } else { &[] };
    name.set_markup(&highlight(&item.key.name, name_positions));
    row_box.append(&name);

    let detail = label("", &["mj-dim"]);
    detail.set_hexpand(true);
    detail.set_ellipsize(gtk::pango::EllipsizeMode::End);
    if let Some(text) = &item.detail {
        let positions =
            if hit.field == Field::Generic && item.detail_is_generic { hit.positions.as_slice() } else { &[] };
        detail.set_markup(&highlight(text, positions));
    }
    row_box.append(&detail);

    let hint = kbd("↵");
    hint.set_visible(false);
    row_box.append(&hint);

    let row = gtk::ListBoxRow::builder().child(&row_box).focusable(false).build();
    row.update_property(&[gtk::accessible::Property::Label(&item.key.name)]);
    (row, hint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlight_bolds_runs_and_escapes() {
        assert_eq!(highlight("Settings", &[0, 1, 2, 3]), "<b>Sett</b>ings");
        assert_eq!(highlight("A&B <x>", &[0, 2]), "<b>A</b>&amp;<b>B</b> &lt;x&gt;");
        assert_eq!(highlight("plain", &[]), "plain");
    }

    #[test]
    fn clip_shortens_long_queries() {
        assert_eq!(clip("short", 8), "short");
        assert_eq!(clip("abcdefghij", 5), "abcd…");
    }
}
