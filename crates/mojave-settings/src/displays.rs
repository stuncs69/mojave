use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use mojave_core::config::{Displays, OutputConfig, Placement};
use mojave_core::ipc::{Request, Response};
use mojave_core::system::{OutputInfo, Resolution};
use mojave_platform::{PlatformError, layout};
use mojave_ui::{Ctx, Icon, daemon, widgets};

use crate::form::{self, row};

const CONFIRM_SECS: u32 = 15;
const POLL: Duration = Duration::from_secs(5);
const SETTLE: Duration = Duration::from_millis(1500);

pub async fn reload_daemon(ctx: &Ctx) -> bool {
    !ctx.preview && matches!(daemon::request(Request::ReloadConfig).await, Ok(Response::Ok))
}

fn pretty(r: Resolution) -> String {
    format!("{} × {}", r.width, r.height)
}

fn kind(name: &str) -> &'static str {
    if ["eDP", "LVDS", "DSI"].iter().any(|p| name.starts_with(p)) { "Built-in display" } else { "External display" }
}

struct Page {
    ctx: Ctx,
    status: gtk::Label,
    banner: gtk::Box,
    banner_text: gtk::Label,
    body: gtk::Box,
    footer: gtk::Box,
    outputs: RefCell<Option<Vec<OutputInfo>>>,
    shown: RefCell<Option<(Vec<OutputInfo>, Displays)>>,
    pending: RefCell<Option<Displays>>,
    remaining: Cell<u32>,
    timer: RefCell<Option<glib::SourceId>>,
}

fn weak_fn<A>(page: &Rc<Page>, f: impl Fn(&Rc<Page>, A) + 'static) -> impl Fn(A) + 'static {
    let weak: Weak<Page> = Rc::downgrade(page);
    move |a| {
        if let Some(p) = weak.upgrade() {
            f(&p, a);
        }
    }
}

pub fn page(ctx: &Ctx) -> gtk::Widget {
    let (sw, col) = form::page();

    let banner_text = widgets::label("", &[]);
    banner_text.set_hexpand(true);
    banner_text.set_xalign(0.0);
    banner_text.set_wrap(true);
    let keep = widgets::button(Some(Icon::Check), "Keep");
    keep.add_css_class("mj-primary");
    let revert = widgets::button(None, "Revert");
    let line = widgets::hbox(8);
    line.add_css_class("mj-row");
    line.append(&banner_text);
    line.append(&revert);
    line.append(&keep);
    let banner = widgets::vbox(0);
    banner.add_css_class("mj-card");
    banner.set_margin_top(8);
    banner.append(&line);
    banner.set_visible(false);
    col.append(&banner);

    let status = widgets::caption("");
    status.add_css_class("mj-error");
    status.set_margin_top(8);
    status.set_visible(false);
    col.append(&status);

    let body = widgets::vbox(0);
    col.append(&body);

    let footer = widgets::vbox(0);
    let detect = widgets::button(Some(Icon::Refresh), "Detect");
    form::group(
        &footer,
        "Detection",
        &[row(
            "Detect displays",
            &detect,
            "Looks for screens connected since the last check. Some screens blank for a moment while the driver probes.",
        )],
    );
    col.append(&footer);

    let page = Rc::new(Page {
        ctx: ctx.clone(),
        status,
        banner,
        banner_text,
        body: body.clone(),
        footer,
        outputs: RefCell::default(),
        shown: RefCell::default(),
        pending: RefCell::default(),
        remaining: Cell::new(0),
        timer: RefCell::default(),
    });
    let keep_fn = weak_fn(&page, |p, ()| p.keep());
    keep.connect_clicked(move |_| keep_fn(()));
    let revert_fn = weak_fn(&page, |p, ()| p.revert());
    revert.connect_clicked(move |_| revert_fn(()));
    let detect_fn = weak_fn(&page, |p, ()| p.load(true));
    detect.connect_clicked(move |_| detect_fn(()));
    let poll = weak_fn(&page, |p, ()| p.load(false));
    form::while_mapped(&body, POLL, move || poll(()));
    let render = weak_fn(&page, |p, ()| p.render());
    form::on_config(ctx, &body, move |_, _| render(()));
    let leave = weak_fn(&page, |p, ()| p.revert());
    body.connect_unmap(move |_| leave(()));
    page.load(true);
    sw.connect_destroy(move |_| {
        let _ = &page;
    });
    sw.upcast()
}

impl Page {
    fn load(self: &Rc<Self>, probe: bool) {
        let display = self.ctx.platform.display.clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let r = gtk::gio::spawn_blocking(move || display.outputs(probe)).await;
            let Some(p) = weak.upgrade() else { return };
            match r {
                Ok(Ok(outputs)) => {
                    *p.outputs.borrow_mut() = Some(outputs);
                    p.render();
                }
                Ok(Err(PlatformError::Unsupported(_))) => p.unsupported(),
                Ok(Err(e)) => p.error(&format!("Couldn't read the displays: {e}.")),
                Err(_) => p.error("The display backend crashed."),
            }
        });
    }

    fn error(&self, text: &str) {
        self.status.set_text(text);
        self.status.set_visible(true);
    }

    fn unsupported(&self) {
        clear(&self.body);
        self.footer.set_visible(false);
        self.body.append(&widgets::empty_state(
            Icon::Display,
            "Display settings aren't available",
            "This platform arranges its screens itself. On FreeBSD, Mojave sets them up through xrandr.",
        ));
    }

    fn render(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            let Some(p) = weak.upgrade() else { return };
            let Some(outputs) = p.outputs.borrow().clone() else { return };
            let state = (outputs, p.ctx.config.get().displays.clone());
            if p.shown.borrow().as_ref() != Some(&state) {
                p.rebuild(&state.0, &state.1);
                *p.shown.borrow_mut() = Some(state);
            }
        });
    }

    fn rebuild(self: &Rc<Self>, outputs: &[OutputInfo], displays: &Displays) {
        clear(&self.body);
        let connected: Vec<&OutputInfo> = outputs.iter().filter(|o| o.connected).collect();
        if connected.is_empty() {
            self.body.append(&widgets::empty_state(
                Icon::Display,
                "No display found",
                "Connect a screen, then choose Detect.",
            ));
            return;
        }
        let primary = layout::primary(outputs, displays).map(|o| o.name.as_str());
        let active = connected.iter().filter(|o| displays.output(&o.name).enabled).count();
        for o in connected {
            self.output_group(o, &displays.output(&o.name), primary == Some(o.name.as_str()), active);
        }
    }

    fn output_group(self: &Rc<Self>, o: &OutputInfo, c: &OutputConfig, primary: bool, active: usize) {
        let edit = |f: fn(&mut OutputConfig, u32), risky: fn(&OutputConfig, u32) -> bool| {
            let name = o.name.clone();
            weak_fn(self, move |p, v: u32| {
                let current = p.ctx.config.get().displays.output(&name);
                let risky = risky(&current, v);
                p.commit(|d| f(d.outputs.entry(name.clone()).or_default(), v), risky);
            })
        };

        let enabled = widgets::Switch::new();
        enabled.set_active(c.enabled);
        let only = c.enabled && active == 1;
        enabled.widget.set_sensitive(!only);
        let on = edit(|c, v| c.enabled = v != 0, |_, _| true);
        enabled.connect_toggled(move |v| on(u32::from(v)));
        let mut rows = vec![row(
            "Enabled",
            &enabled.widget,
            if only { "The only active display can't be switched off." } else { "" },
        )];

        let preferred = o.preferred().map_or_else(|| "Preferred".to_owned(), |r| format!("Preferred ({})", pretty(r)));
        let labels: Vec<String> = std::iter::once(preferred).chain(o.modes.iter().map(|m| pretty(m.size))).collect();
        let resolution = gtk::DropDown::from_strings(&labels.iter().map(String::as_str).collect::<Vec<_>>());
        let selected = c.mode.and_then(|m| o.modes.iter().position(|x| x.size == m)).map_or(0, |i| i + 1);
        resolution.set_selected(selected as u32);
        resolution.set_sensitive(c.enabled);
        let sizes: Vec<Resolution> = o.modes.iter().map(|m| m.size).collect();
        let name = o.name.clone();
        let set_mode = weak_fn(self, move |p, i: u32| {
            let mode = i.checked_sub(1).and_then(|i| sizes.get(i as usize).copied());
            p.commit(|d| d.outputs.entry(name.clone()).or_default().mode = mode, true);
        });
        resolution.connect_selected_notify(move |d| set_mode(d.selected()));
        rows.push(row("Resolution", &resolution, ""));

        if primary {
            let workspaces = self.ctx.config.get().tiling.workspaces;
            let note = widgets::label("Yes", &["mj-dim"]);
            rows.push(row("Primary display", &note, &format!("Workspaces 1–{workspaces} live here.")));
        } else {
            let labels = Placement::ALL.map(Placement::label);
            let placement = gtk::DropDown::from_strings(&labels);
            let index = Placement::ALL.iter().position(|p| *p == c.placement).unwrap_or(0);
            placement.set_selected(index as u32);
            placement.set_sensitive(c.enabled);
            let place = edit(
                |c, i| c.placement = Placement::ALL[i as usize],
                |c, i| c.placement == Placement::Mirror || Placement::ALL[i as usize] == Placement::Mirror,
            );
            placement.connect_selected_notify(move |d| place(d.selected()));
            rows.push(row("Position", &placement, ""));

            let make = widgets::button(None, "Make primary");
            make.set_sensitive(c.enabled);
            let name = o.name.clone();
            let promote = weak_fn(self, move |p, ()| {
                p.commit(
                    |d| {
                        d.outputs.values_mut().for_each(|c| c.primary = false);
                        d.outputs.entry(name.clone()).or_default().primary = true;
                    },
                    true,
                );
            });
            make.connect_clicked(move |_| promote(()));
            rows.push(row("Primary display", &make, ""));
        }
        form::group(&self.body, &format!("{} · {}", kind(&o.name), o.name), &rows);
    }

    fn commit(self: &Rc<Self>, edit: impl FnOnce(&mut Displays), risky: bool) {
        let before = self.ctx.config.get().displays.clone();
        let mut after = before.clone();
        edit(&mut after);
        if after == before {
            return;
        }
        let outputs = self.outputs.borrow().clone().unwrap_or_default();
        if let Err(e) = layout::plan(&outputs, &after) {
            self.error(&format!("Not changed: {e}."));
            self.shown.take();
            self.render();
            return;
        }
        self.status.set_visible(false);
        if risky && self.pending.borrow().is_none() {
            *self.pending.borrow_mut() = Some(pin_primary(&outputs, before));
        }
        self.ctx.config.update(|c| c.displays = after);
        self.apply();
        if risky {
            self.countdown();
        }
    }

    fn apply(self: &Rc<Self>) {
        let (ctx, weak) = (self.ctx.clone(), Rc::downgrade(self));
        glib::spawn_future_local(async move {
            if !reload_daemon(&ctx).await {
                let (display, displays) = (ctx.platform.display.clone(), ctx.config.get().displays.clone());
                let r = gtk::gio::spawn_blocking(move || display.apply_outputs(&displays)).await;
                if let (Some(p), Ok(Err(e))) = (weak.upgrade(), r) {
                    p.error(&format!("Saved, but not applied: {e}."));
                }
            }
            glib::timeout_future(SETTLE).await;
            if let Some(p) = weak.upgrade() {
                p.load(false);
            }
        });
    }

    fn countdown(self: &Rc<Self>) {
        self.remaining.set(CONFIRM_SECS);
        self.update_banner();
        self.banner.set_visible(true);
        if let Some(id) = self.timer.take() {
            id.remove();
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_seconds_local(1, move || {
            let Some(p) = weak.upgrade() else { return glib::ControlFlow::Break };
            let left = p.remaining.get().saturating_sub(1);
            p.remaining.set(left);
            if left > 0 {
                p.update_banner();
                return glib::ControlFlow::Continue;
            }
            p.timer.take();
            p.revert();
            glib::ControlFlow::Break
        });
        *self.timer.borrow_mut() = Some(id);
    }

    fn update_banner(&self) {
        self.banner_text.set_text(&format!("Keep these display settings? Reverting in {} s.", self.remaining.get()));
    }

    fn finish(&self) -> Option<Displays> {
        if let Some(id) = self.timer.take() {
            id.remove();
        }
        self.banner.set_visible(false);
        self.pending.take()
    }

    fn keep(&self) {
        self.finish();
    }

    fn revert(self: &Rc<Self>) {
        if let Some(before) = self.finish() {
            self.ctx.config.update(|c| c.displays = before);
            self.apply();
        }
    }
}

fn pin_primary(outputs: &[OutputInfo], mut displays: Displays) -> Displays {
    if let Some(name) = layout::primary(outputs, &displays).map(|o| o.name.clone()) {
        displays.outputs.values_mut().for_each(|c| c.primary = false);
        displays.outputs.entry(name).or_default().primary = true;
    }
    displays
}

pub fn clear(b: &gtk::Box) {
    while let Some(child) = b.first_child() {
        b.remove(&child);
    }
}
