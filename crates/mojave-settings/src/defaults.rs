use std::rc::Rc;

use gtk::prelude::*;
use mojave_core::system::AppEntry;
use mojave_platform::PlatformError;
use mojave_platform::mime_apps::{self, CATEGORIES, Category, Defaults};
use mojave_ui::{Ctx, widgets};

use crate::form;

struct View {
    ctx: Ctx,
    card: gtk::Box,
    error: gtk::Label,
}

pub fn page(ctx: &Ctx) -> gtk::Widget {
    let (sw, col) = form::page();
    let cap = widgets::caption("Apps that open links, folders and files. Files you open from now on use them.");
    col.append(&cap);
    let error = widgets::caption("");
    error.add_css_class("mj-error");
    error.set_visible(false);
    col.append(&error);
    col.append(&widgets::section("Default apps"));
    let card = widgets::vbox(0);
    card.add_css_class("mj-card");
    col.append(&card);

    let view = Rc::new(View { ctx: ctx.clone(), card, error });
    sw.connect_map(move |_| view.refresh());
    sw.upcast()
}

fn dropdown(title: &str, items: &[String], selected: usize) -> gtk::DropDown {
    let d = gtk::DropDown::from_strings(&items.iter().map(String::as_str).collect::<Vec<_>>());
    d.set_selected(selected as u32);
    d.set_width_request(220);
    d.update_property(&[gtk::accessible::Property::Label(title)]);
    d
}

impl View {
    fn refresh(self: &Rc<Self>) {
        while let Some(child) = self.card.first_child() {
            self.card.remove(&child);
        }
        let platform = &self.ctx.platform.default_apps;
        let apps = platform.handlers();
        match platform.defaults() {
            Ok(defaults) => {
                self.error.set_visible(false);
                for category in CATEGORIES {
                    self.card.append(&self.category_row(category, &apps, &defaults));
                }
            }
            Err(PlatformError::Unsupported(_)) => {}
            Err(e) => self.fail(&format!("Couldn't read mimeapps.list: {e}")),
        }
        self.card.append(&self.terminal_row(&apps));
    }

    fn fail(&self, message: &str) {
        self.error.set_text(message);
        self.error.set_visible(true);
    }

    fn category_row(self: &Rc<Self>, category: &'static Category, apps: &[AppEntry], defaults: &Defaults) -> gtk::Box {
        let handlers: Vec<AppEntry> = category.handlers(apps).into_iter().cloned().collect();
        let current = category.current(defaults);
        let mut items = vec!["System default".to_owned()];
        items.extend(handlers.iter().map(|a| a.name.clone()));
        let mut selected = current.and_then(|id| handlers.iter().position(|a| a.id == id)).map_or(0, |p| p + 1);
        if let Some(id) = current
            && selected == 0
        {
            items.push(format!("{} (not installed)", id.trim_end_matches(".desktop")));
            selected = items.len() - 1;
        }
        let d = dropdown(category.title, &items, selected);
        d.set_sensitive(items.len() > 1);
        let caption = if handlers.is_empty() { "No installed app opens these files." } else { "" };
        let view = Rc::downgrade(self);
        d.connect_selected_notify(move |d| {
            let Some(view) = view.upgrade() else { return };
            let pick = d.selected() as usize;
            if pick > handlers.len() {
                return;
            }
            let app = pick.checked_sub(1).map(|i| &handlers[i]);
            match view.ctx.platform.default_apps.set_defaults(&category.changes(app)) {
                Ok(()) => view.error.set_visible(false),
                Err(e) => view.fail(&format!("Couldn't save the default {}: {e}", category.title.to_lowercase())),
            }
        });
        form::row(category.title, &d, caption)
    }

    fn terminal_row(self: &Rc<Self>, apps: &[AppEntry]) -> gtk::Box {
        let (mut items, terminals): (Vec<String>, Vec<String>) =
            mime_apps::terminals(apps).into_iter().map(|a| (a.name.clone(), a.exec.clone())).unzip();
        let command = self.ctx.config.get().launcher.terminal.clone();
        let program = |c: &str| c.split_whitespace().next().map(str::to_owned);
        let selected = match terminals.iter().position(|t| *t == command || program(t) == program(&command)) {
            Some(i) => i,
            None => {
                items.push(format!("{command} (custom)"));
                items.len() - 1
            }
        };
        let d = dropdown("Terminal", &items, selected);
        d.set_sensitive(items.len() > 1);
        let ctx = self.ctx.clone();
        d.connect_selected_notify(move |d| {
            if let Some(exec) = terminals.get(d.selected() as usize) {
                ctx.config.update(|c| c.launcher.terminal = exec.clone());
            }
        });
        form::row("Terminal", &d, "Also set on the Launcher page.")
    }
}
