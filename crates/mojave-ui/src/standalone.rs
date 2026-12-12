use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use mojave_core::config::Action;
use mojave_core::ipc::Request;
use mojave_core::paths;
use mojave_core::window::{self as roles, WindowRole};
use mojave_platform::Platform;

use crate::ctx::{Clock, ConfigHandle, Ctx, Host};
use crate::theme::ThemeController;
use crate::{appearance, daemon};

pub struct AppSpec {
    pub name: &'static str,
    pub id: &'static str,
    pub title: &'static str,
    pub width: i32,
    pub height: i32,
}

struct StandaloneHost;

fn sibling(name: &str) -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(name)))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from(name))
}

fn spawn(cmd: &mut Command) {
    if let Err(e) = cmd.stdin(Stdio::null()).stdout(Stdio::null()).spawn() {
        eprintln!("mojave: {e}");
    }
}

pub fn spawn_component(name: &str) {
    spawn(&mut Command::new(sibling(name)));
}

pub fn spawn_shell(cmd: &str) {
    spawn(Command::new("/bin/sh").arg("-c").arg(cmd));
}

impl Host for StandaloneHost {
    fn perform(&self, action: &Action) {
        match action {
            Action::Settings => spawn_component("mojave-settings"),
            Action::Files => spawn_component("mojave-files"),
            Action::Monitor => spawn_component("mojave-monitor"),
            Action::Exec(cmd) => spawn_shell(cmd),
            other => {
                let req = Request::Action(other.clone());
                glib::spawn_future_local(async move {
                    if let Err(e) = daemon::request(req).await {
                        eprintln!("mojave: forwarding action to mojaved: {e}");
                    }
                });
            }
        }
    }
}

pub fn context(platform: Platform, preview: bool) -> Ctx {
    let display = gtk::gdk::Display::default().expect("a display");
    let config = ConfigHandle::load(paths::config_file());
    let clock = Clock::default();
    let initial = appearance::target(&config.get(), &clock.now());
    let theme = ThemeController::install(&display, initial);
    {
        let a = &config.get().appearance;
        theme.set_style(a.style);
        theme.set_fonts(&a.ui_font, &a.mono_font, a.font_size);
        theme.set_background_alpha(a.background_alpha());
    }
    let ctx = Ctx::new(platform, theme, config, clock, preview);
    appearance::drive(&ctx);
    ctx
}

pub fn run(spec: AppSpec, build: impl Fn(&Ctx) -> gtk::Widget + 'static) -> glib::ExitCode {
    crate::window::init(spec.name);
    let role = roles::component(spec.name).map_or(WindowRole::App, |c| c.role);
    let app = gtk::Application::builder().application_id(spec.id).build();
    let build = Rc::new(build);
    app.connect_activate(move |app| {
        if let Some(w) = app.active_window() {
            crate::window::show(&w, role);
            return;
        }
        let ctx = context(Platform::native(), false);
        ctx.set_host(Rc::new(StandaloneHost));
        daemon::bridge(&ctx, false);
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title(spec.title)
            .default_width(spec.width)
            .default_height(spec.height)
            .css_classes(["mojave"])
            .child(&build(&ctx))
            .build();
        crate::window::assign(&window, role, &ctx);
        crate::window::show(&window, role);
    });

    app.run_with_args::<&str>(&[])
}
