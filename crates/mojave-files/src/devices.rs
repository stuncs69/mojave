use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gio, glib};
use mojave_platform::media::{MEDIA_ROOT, Volume};
use mojave_ui::Icon;
use mojave_ui::widgets::{self, hbox, icon_button, label, vbox};

use crate::Files;

const POLL: Duration = Duration::from_secs(2);

pub(crate) struct Devices {
    pub section: gtk::Box,
    list: gtk::Box,
    volumes: RefCell<Vec<Volume>>,
    pub rows: RefCell<Vec<(PathBuf, gtk::Button)>>,
    ejected: RefCell<HashSet<PathBuf>>,
    ejecting: RefCell<HashSet<PathBuf>>,
    error: RefCell<Option<String>>,
    scanning: Cell<bool>,
}

impl Devices {
    pub fn new() -> Self {
        let section = vbox(1);
        section.append(&widgets::section("Devices"));
        let list = vbox(1);
        section.append(&list);
        section.set_visible(false);
        section.set_hexpand(false);
        Self {
            section,
            list,
            volumes: RefCell::default(),
            rows: RefCell::default(),
            ejected: RefCell::default(),
            ejecting: RefCell::default(),
            error: RefCell::default(),
            scanning: Cell::new(false),
        }
    }

    pub fn holds(&self, dir: &Path) -> bool {
        (dir.starts_with(MEDIA_ROOT) && dir != Path::new(MEDIA_ROOT))
            || self.volumes.borrow().iter().any(|v| dir.starts_with(&v.path))
    }
}

impl Files {
    pub(crate) fn wire_devices(self: &Rc<Self>) {
        self.refresh_devices();
        let this = Rc::downgrade(self);
        glib::timeout_add_local(POLL, move || match this.upgrade() {
            Some(this) => {
                this.refresh_devices();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
    }

    pub(crate) fn refresh_devices(self: &Rc<Self>) {
        if self.devices.scanning.replace(true) {
            return;
        }
        let media = self.ctx.platform.media.clone();
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = this)]
            self,
            async move {
                let result = gio::spawn_blocking(move || media.volumes().map_err(|e| e.to_string()))
                    .await
                    .unwrap_or_else(|_| Err("the device scan crashed".into()));
                this.devices.scanning.set(false);
                match result {
                    Ok(volumes) => {
                        this.devices.error.take();
                        this.show_volumes(volumes);
                    }
                    Err(e) if this.devices.error.borrow().as_ref() != Some(&e) => {
                        this.say(&format!("Can't list removable devices: {e}"));
                        *this.devices.error.borrow_mut() = Some(e);
                    }
                    Err(_) => {}
                }
            }
        ));
    }

    fn show_volumes(self: &Rc<Self>, volumes: Vec<Volume>) {
        let expired = {
            let mut ejected = self.devices.ejected.borrow_mut();
            let n = ejected.len();
            ejected.retain(|p| volumes.iter().any(|v| v.path == *p && !v.mounted));
            ejected.len() != n
        };
        if !expired && *self.devices.volumes.borrow() == volumes {
            return;
        }
        *self.devices.volumes.borrow_mut() = volumes;
        self.render_devices();
    }

    fn render_devices(self: &Rc<Self>) {
        let d = &self.devices;
        while let Some(c) = d.list.first_child() {
            d.list.remove(&c);
        }
        let mut rows = Vec::new();
        for v in d.volumes.borrow().iter() {
            let row = hbox(2);
            let (b, l) = widgets::nav_button(Icon::Disk, &v.label);
            b.add_css_class("mj-place");
            b.set_hexpand(true);
            let detail =
                [v.device.as_deref(), v.fstype.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            let tip = if detail.is_empty() {
                v.path.display().to_string()
            } else {
                format!("{}\n{detail}", v.path.display())
            };
            b.set_tooltip_text(Some(&tip));
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
            l.set_max_width_chars(16);
            let path = v.path.clone();
            b.connect_clicked(glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |_| this.go(path.clone())
            ));
            row.append(&b);
            let item = vbox(0);
            item.append(&row);
            if d.ejecting.borrow().contains(&v.path) {
                let spinner = gtk::Spinner::builder().spinning(true).valign(gtk::Align::Center).build();
                spinner.set_margin_end(6);
                spinner.update_property(&[gtk::accessible::Property::Label("Ejecting")]);
                row.append(&spinner);
            } else if d.ejected.borrow().contains(&v.path) {
                let safe = label("Safe to remove", &["mj-caption", "mj-dim"]);
                safe.set_halign(gtk::Align::Start);
                safe.set_margin_start(28);
                item.append(&safe);
            } else if v.mounted {
                let eject = icon_button(Icon::Eject, &format!("Eject {}", v.label));
                let volume = v.clone();
                eject.connect_clicked(glib::clone!(
                    #[weak(rename_to = this)]
                    self,
                    move |_| this.eject(volume.clone())
                ));
                row.append(&eject);
            }
            d.list.append(&item);
            rows.push((v.path.clone(), b));
        }
        d.section.set_visible(!rows.is_empty());
        *d.rows.borrow_mut() = rows;
        self.update_nav();
    }

    fn eject(self: &Rc<Self>, volume: Volume) {
        if self.cwd.borrow().starts_with(&volume.path) {
            self.go(self.home.clone());
        }
        self.devices.ejecting.borrow_mut().insert(volume.path.clone());
        self.render_devices();
        let media = self.ctx.platform.media.clone();
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = this)]
            self,
            async move {
                let v = volume.clone();
                let result = gio::spawn_blocking(move || media.eject(&v).map_err(|e| e.to_string()))
                    .await
                    .unwrap_or_else(|_| Err("the eject helper crashed".into()));
                this.devices.ejecting.borrow_mut().remove(&volume.path);
                match result {
                    Ok(()) => {
                        this.devices.ejected.borrow_mut().insert(volume.path.clone());
                        this.say(&format!("“{}” can be safely removed", volume.label));
                    }
                    Err(e) => this.say(&format!("Couldn't eject “{}”: {e}", volume.label)),
                }
                this.render_devices();
                this.refresh_devices();
            }
        ));
    }
}
