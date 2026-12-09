use std::rc::Rc;
use std::thread;

use gtk::glib;
use gtk::prelude::*;
use mojave_core::config::Action;
use mojave_core::ipc::{Event, Request, Response, Topic};
use mojave_core::phase::AppearanceMode;
use mojave_platform::{Platform, PlatformError};
use mojave_theme::export;
use mojave_ui::{Ctx, Host, daemon, standalone};

use crate::bar::Bar;

struct SessionHost {
    ctx: Ctx,
    bar: Rc<Bar>,
}

impl Host for SessionHost {
    fn perform(&self, action: &Action) {
        match action {
            Action::Launcher => standalone::spawn_component("mojave-launcher"),
            Action::ControlCenter => self.bar.toggle_control(),
            Action::Notifications => self.bar.toggle_history(),
            Action::Settings => standalone::spawn_component("mojave-settings"),
            Action::Files => standalone::spawn_component("mojave-files"),
            Action::Monitor => standalone::spawn_component("mojave-monitor"),
            Action::NextPhase => {
                let next = self.ctx.theme.appearance().state.dominant().next();
                self.ctx.config.update(|c| c.appearance.mode = AppearanceMode::Fixed(next));
            }
            Action::Workspace(n) => {
                let wm = self.ctx.platform.wm.clone();
                let index = n.saturating_sub(1);
                glib::spawn_future_local(async move {
                    if let Ok(Err(e)) = gtk::gio::spawn_blocking(move || wm.focus_workspace(index)).await {
                        eprintln!("mojave-shell: {e}");
                    }
                });
            }
            action if action.runs_in_daemon() => {
                let req = Request::Action(action.clone());
                let (ctx, label) = (self.ctx.clone(), action.label());
                glib::spawn_future_local(async move {
                    match daemon::request(req).await {
                        Ok(Response::Error { message }) => {
                            ctx.notify(&label, "Action failed", &message, None);
                        }
                        Err(e) => eprintln!("mojave-shell: {e}"),
                        Ok(_) => {}
                    }
                });
            }
            other => standalone::spawn_shell(&export::action_command(other, &self.ctx.config.get())),
        }
    }

    fn dismiss_overlays(&self) {
        self.bar.popdown();
    }
}

fn watch_workspaces(ctx: &Ctx, bar: &Rc<Bar>) {
    let wm = ctx.platform.wm.clone();
    let (tx, rx) = async_channel::bounded(8);
    thread::Builder::new()
        .name("wm-watch".into())
        .spawn(move || {
            if let Ok(ws) = wm.workspaces() {
                let _ = tx.send_blocking(ws);
            }
            match wm.watch(&mut |ws| {
                let _ = tx.send_blocking(ws);
            }) {
                Err(PlatformError::Unsupported(what)) => {
                    eprintln!("mojave-shell: {what} is unavailable; no workspace indicators")
                }
                Err(e) => eprintln!("mojave-shell: window manager connection ended: {e}"),
                Ok(()) => {}
            }
        })
        .expect("spawn wm watcher");
    let bar = bar.clone();
    glib::spawn_future_local(async move {
        while let Ok(ws) = rx.recv().await {
            bar.set_workspaces(&ws);
        }
    });
}

fn watch_osd(ctx: &Ctx, bar: &Rc<Bar>) {
    let indicator = mojave_notify::indicator(&bar.widget);
    let rx = daemon::subscribe(vec![Topic::Osd]);
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        while let Ok(event) = rx.recv().await {
            if let Event::Osd(osd) = event {
                indicator.show(&osd);
                ctx.feed.refresh_status();
            }
        }
    });
}

pub fn run() -> glib::ExitCode {
    let app = gtk::Application::builder().application_id("org.mojave.Shell").build();
    app.connect_activate(|app| {
        if app.active_window().is_some() {
            return;
        }
        let ctx = standalone::context(Platform::native(), false);
        let control = mojave_control::build(&ctx);
        let history = mojave_notify::history(&ctx);
        let bar = Bar::new(&ctx, &control, &history);
        let width = gtk::gdk::Display::default()
            .and_then(|d| d.monitors().item(0))
            .and_downcast::<gtk::gdk::Monitor>()
            .map(|m| m.geometry().width())
            .unwrap_or(1366);

        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title("mojave-shell")
            .decorated(false)
            .resizable(false)
            .default_width(width)
            .default_height(ctx.config.get().bar.height as i32)
            .css_classes(["mojave"])
            .child(&bar.widget)
            .build();
        ctx.set_host(Rc::new(SessionHost { ctx: ctx.clone(), bar: bar.clone() }));
        watch_workspaces(&ctx, &bar);
        daemon::bridge(&ctx);
        mojave_notify::popup_host(&ctx, &bar.widget);
        watch_osd(&ctx, &bar);
        window.present();
    });
    app.run_with_args::<&str>(&[])
}
