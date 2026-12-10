use std::cell::RefCell;
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use mojave_core::system::AppEntry;
use mojave_platform::desktop_entry::{self, AutostartEntry};
use mojave_ui::{Ctx, Icon, IconView, widgets};

use crate::form;

struct Dirs {
    user: PathBuf,
    system: Vec<PathBuf>,
    data: Vec<PathBuf>,
}

impl Dirs {
    fn new(ctx: &Ctx) -> Option<Self> {
        if ctx.preview {
            let user = std::env::temp_dir().join("mojave-preview-autostart");
            return Some(Self { user, system: Vec::new(), data: Vec::new() });
        }
        Some(Self {
            user: desktop_entry::autostart_user_dir()?,
            system: desktop_entry::autostart_system_dirs(),
            data: desktop_entry::xdg_data_dirs(),
        })
    }

    fn scan(&self) -> Vec<AutostartEntry> {
        desktop_entry::scan_autostart(Some(&self.user), &self.system, &desktop_entry::current_desktops())
    }
}

struct View {
    dirs: Dirs,
    card: gtk::Box,
    count: gtk::Label,
    error: gtk::Label,
}

pub fn page(ctx: &Ctx) -> gtk::Widget {
    let Some(dirs) = Dirs::new(ctx) else {
        return widgets::empty_state(
            Icon::Warning,
            "Startup apps are unavailable",
            "Neither XDG_CONFIG_HOME nor HOME is set.",
        )
        .upcast();
    };
    let (sw, col) = form::page();

    let head = widgets::hstack(widgets::Gap::Lg);
    let count = widgets::label("", &["mj-dim"]);
    count.set_hexpand(true);
    head.append(&count);
    col.append(&head);

    let cap = widgets::caption("These apps start when you log in. Changes take effect at the next login.");
    cap.set_margin_top(4);
    col.append(&cap);
    let error = widgets::caption("");
    error.add_css_class("mj-error");
    error.set_visible(false);
    col.append(&error);

    col.append(&widgets::section("Apps"));
    let card = widgets::vbox(0);
    card.add_css_class("mj-card");
    col.append(&card);

    let view = Rc::new(View { dirs, card, count, error });
    head.append(&picker(ctx, &view));
    sw.connect_map(move |_| view.refresh());
    sw.upcast()
}

impl View {
    fn refresh(self: &Rc<Self>) {
        while let Some(child) = self.card.first_child() {
            self.card.remove(&child);
        }
        let entries = self.dirs.scan();
        self.count.set_text(&match entries.len() {
            1 => "1 app".to_owned(),
            n => format!("{n} apps"),
        });
        if entries.is_empty() {
            self.card.append(&widgets::empty_state(
                Icon::Apps,
                "No startup apps",
                "Use Add app to start one when you log in.",
            ));
        }
        for entry in entries {
            self.card.append(&self.row(Rc::new(entry)));
        }
    }

    fn row(self: &Rc<Self>, entry: Rc<AutostartEntry>) -> gtk::Box {
        let controls = widgets::hstack(widgets::Gap::Md);
        if entry.user && entry.system.is_none() {
            let remove = widgets::icon_button(Icon::Trash, &format!("Remove {}", entry.app.name));
            let (view, e) = (Rc::downgrade(self), entry.clone());
            remove.connect_clicked(move |_| {
                if let Some(v) = view.upgrade() {
                    v.apply(fs::remove_file(v.dirs.user.join(&e.app.id)));
                }
            });
            controls.append(&remove);
        }
        let switch = widgets::Switch::new();
        switch.set_active(entry.enabled);
        switch.set_accessible_label(&format!("Start {} at login", entry.app.name));
        let view = Rc::downgrade(self);
        let e = entry.clone();
        switch.connect_toggled(move |on| {
            if let Some(v) = view.upgrade() {
                v.apply(desktop_entry::set_autostart_enabled(&v.dirs.user, &e, on));
            }
        });
        controls.append(&switch.widget);
        form::row(&entry.app.name, &controls, entry.app.comment.as_deref().unwrap_or(""))
    }

    fn apply(self: &Rc<Self>, result: io::Result<()>) {
        match result {
            Ok(()) => self.error.set_visible(false),
            Err(e) => {
                self.error.set_text(&format!("Couldn't save the change: {e}"));
                self.error.set_visible(true);
            }
        }
        let view = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(v) = view.upgrade() {
                v.refresh();
            }
        });
    }
}

fn app_row(app: &AppEntry) -> gtk::ListBoxRow {
    let b = widgets::vstack(widgets::Gap::Xs);
    b.set_margin_top(4);
    b.set_margin_bottom(4);
    b.set_margin_start(6);
    b.set_margin_end(6);
    let name = widgets::label(&app.name, &[]);
    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
    b.append(&name);
    if let Some(about) = app.comment.as_deref().or(app.generic_name.as_deref()) {
        let c = widgets::label(about, &["mj-caption", "mj-dim"]);
        c.set_ellipsize(gtk::pango::EllipsizeMode::End);
        b.append(&c);
    }
    let row = gtk::ListBoxRow::builder().child(&b).build();
    row.update_property(&[gtk::accessible::Property::Label(&app.name)]);
    row
}

fn picker(ctx: &Ctx, view: &Rc<View>) -> gtk::MenuButton {
    let search = gtk::SearchEntry::builder().placeholder_text("Search apps").build();
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Browse).build();
    list.set_placeholder(Some(&widgets::label("No apps to add", &["mj-dim"])));
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(320)
        .child(&list)
        .build();
    let content = widgets::vstack(widgets::Gap::Md);
    content.set_size_request(280, -1);
    content.append(&search);
    content.append(&scroll);
    let popover = gtk::Popover::builder().child(&content).build();

    let label = widgets::hstack(widgets::Gap::Md);
    label.append(&IconView::new(Icon::Plus, 14).widget);
    label.append(&gtk::Label::new(Some("Add app")));
    let button = gtk::MenuButton::builder().child(&label).popover(&popover).build();

    let apps: Rc<RefCell<Vec<AppEntry>>> = Rc::default();
    let (c, v, a, l, s) = (ctx.clone(), Rc::downgrade(view), apps.clone(), list.clone(), search.clone());
    popover.connect_show(move |_| {
        let Some(v) = v.upgrade() else { return };
        let present: HashSet<String> = v.dirs.scan().into_iter().map(|e| e.app.id).collect();
        let fresh = c.platform.apps.applications().into_iter().filter(|app| !present.contains(&app.id)).collect();
        l.remove_all();
        *a.borrow_mut() = fresh;
        for app in a.borrow().iter() {
            l.append(&app_row(app));
        }
        s.set_text("");
        s.grab_focus();
    });

    let (a, s) = (apps.clone(), search.downgrade());
    list.set_filter_func(move |row| {
        let query = s.upgrade().map(|s| s.text().to_lowercase()).unwrap_or_default();
        query.is_empty()
            || a.borrow().get(row.index().max(0) as usize).is_some_and(|app| app.name.to_lowercase().contains(&query))
    });
    let l = list.downgrade();
    search.connect_search_changed(move |_| {
        if let Some(l) = l.upgrade() {
            l.invalidate_filter();
        }
    });
    let l = list.downgrade();
    search.connect_activate(move |_| {
        let Some(l) = l.upgrade() else { return };
        if let Some(row) = (0..).map_while(|i| l.row_at_index(i)).find(|r| r.is_child_visible()) {
            row.activate();
        }
    });

    let (v, p) = (Rc::downgrade(view), popover.downgrade());
    list.connect_row_activated(move |_, row| {
        let app = apps.borrow().get(row.index().max(0) as usize).cloned();
        if let Some(p) = p.upgrade() {
            p.popdown();
        }
        if let (Some(v), Some(app)) = (v.upgrade(), app) {
            v.apply(desktop_entry::add_autostart(&v.dirs.user, &app, &v.dirs.data));
        }
    });
    button
}
