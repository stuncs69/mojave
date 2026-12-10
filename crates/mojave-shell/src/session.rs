use std::rc::Rc;
use std::thread;

use gtk::glib;
use gtk::prelude::*;
use mojave_core::config::Action;
use mojave_core::ipc::{Event, Request, Response, Topic};
use mojave_core::phase::AppearanceMode;
use mojave_core::system::{WindowInfo, WorkspaceInfo};
use mojave_platform::{Platform, PlatformError, WmEvent};
use mojave_theme::export;
use mojave_ui::{Ctx, Host, daemon, standalone};

use crate::bar::Bar;
use crate::placement;
use crate::windows::FocusFn;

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
            Action::Shortcuts => self.bar.toggle_shortcuts(),
            Action::SwitchWindow => {
                let (wm, bar) = (self.ctx.platform.wm.clone(), self.bar.clone());
                glib::spawn_future_local(async move {
                    if let Ok(Ok(windows)) = gtk::gio::spawn_blocking(move || wm.windows()).await {
                        bar.set_windows(windows);
                    }
                    bar.toggle_switcher();
                });
            }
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

enum Update {
    Workspaces(Vec<WorkspaceInfo>),
    Windows(Vec<WindowInfo>),
}

fn watch_wm(ctx: &Ctx, bar: &Rc<Bar>) {
    let wm = ctx.platform.wm.clone();
    let (tx, rx) = async_channel::bounded(8);
    thread::Builder::new()
        .name("wm-watch".into())
        .spawn(move || {
            let mut last = None;
            let mut windows = |tx: &async_channel::Sender<Update>| {
                if let Ok(w) = wm.windows()
                    && last.as_ref() != Some(&w)
                {
                    last = Some(w.clone());
                    let _ = tx.send_blocking(Update::Windows(w));
                }
            };
            if let Ok(ws) = wm.workspaces() {
                let _ = tx.send_blocking(Update::Workspaces(ws));
            }
            windows(&tx);
            match wm.watch(&mut |event| match event {
                WmEvent::Workspaces(ws) => {
                    let _ = tx.send_blocking(Update::Workspaces(ws));
                }
                WmEvent::Windows => windows(&tx),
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
        while let Ok(update) = rx.recv().await {
            match update {
                Update::Workspaces(ws) => bar.set_workspaces(&ws),
                Update::Windows(w) => bar.set_windows(w),
            }
        }
    });
}

fn focus_window(platform: &Platform) -> FocusFn {
    let wm = platform.wm.clone();
    Rc::new(move |id| {
        let wm = wm.clone();
        glib::spawn_future_local(async move {
            if let Ok(Err(e)) = gtk::gio::spawn_blocking(move || wm.focus_window(id)).await {
                eprintln!("mojave-shell: {e}");
            }
        });
    })
}

fn watch_osd(ctx: &Ctx, bar: &Rc<Bar>) {
    let indicator = mojave_notify::indicator(ctx, &bar.widget);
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
        let bar = Bar::new(&ctx, &control, &history, focus_window(&ctx.platform));

        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title("mojave-shell")
            .decorated(false)
            .resizable(false)
            .css_classes(["mojave"])
            .child(&bar.widget)
            .build();
        placement::follow(&ctx, &window, &bar);
        ctx.set_host(Rc::new(SessionHost { ctx: ctx.clone(), bar: bar.clone() }));
        watch_wm(&ctx, &bar);
        daemon::bridge(&ctx, true);
        mojave_notify::popup_host(&ctx, &bar.widget);
        watch_osd(&ctx, &bar);
        window.present();
    });
    app.run_with_args::<&str>(&[])
}
