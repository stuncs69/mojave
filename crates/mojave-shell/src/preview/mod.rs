mod capture;
mod console;
mod wm;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use mojave_core::config::{Action, Keybinding};
use mojave_core::ipc::{Osd, OsdKind};
use mojave_core::notify::{NewNotification, Urgency};
use mojave_core::phase::AppearanceMode;
use mojave_core::system::BatteryState;
use mojave_greet::GreeterOptions;
use mojave_greet::backend::MockBackend;
use mojave_greet::users::User;
use mojave_platform::Platform;
use mojave_platform::desktop_entry::SessionEntry;
use mojave_ui::wallpaper::{ViewSource, WallpaperView};
use mojave_ui::widgets::vbox;
use mojave_ui::{Ctx, Host, daemon, format, standalone};

use crate::bar::Bar;
use crate::keys;
use wm::{AppKind, Wm};

pub struct Options {
    pub live: bool,
    pub greeter: bool,
    pub speed: Option<f64>,
    pub at: Option<f64>,
    pub open: Vec<Surface>,
    pub screenshot: Option<String>,
    pub delay_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    App(AppKind),
    Launcher,
    Control,
    Notifications,
    Shortcuts,
    Switcher,
    Notification,
    Osd,
}

pub fn parse_open(list: &str) -> Result<Vec<Surface>, String> {
    list.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            Ok(match s {
                "settings" => Surface::App(AppKind::Settings),
                "files" => Surface::App(AppKind::Files),
                "monitor" => Surface::App(AppKind::Monitor),
                "console" => Surface::App(AppKind::Console),
                "launcher" => Surface::Launcher,
                "control" => Surface::Control,
                "notifications" => Surface::Notifications,
                "shortcuts" => Surface::Shortcuts,
                "switcher" => Surface::Switcher,
                "notification" => Surface::Notification,
                "osd" => Surface::Osd,
                other => return Err(format!("--open: unknown surface `{other}`")),
            })
        })
        .collect()
}

pub fn run(opts: Options) -> glib::ExitCode {
    let app = gtk::Application::builder()
        .application_id("org.mojave.Preview")
        .flags(gtk::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let opts = Rc::new(opts);
    app.connect_activate(move |app| build(app, &opts));
    app.run_with_args::<&str>(&[])
}

struct PreviewHost {
    ctx: Ctx,
    wm: Wm,
    bar: Rc<Bar>,
    launcher: mojave_launcher::Launcher,
    launcher_layer: gtk::Revealer,
    greeter: mojave_greet::Greeter,
    greeter_layer: gtk::Revealer,
    osd: Rc<mojave_notify::Indicator>,
}

impl PreviewHost {
    fn set_launcher(&self, open: bool) {
        if open == self.launcher_layer.reveals_child() {
            return;
        }
        self.bar.popdown();
        self.launcher_layer.set_can_target(open);
        self.launcher_layer.set_reveal_child(open);
        if open {
            self.launcher.reset_and_focus();
        }
    }

    fn open(&self, kind: AppKind) {
        self.set_launcher(false);
        open_app(&self.ctx, &self.wm, kind);
    }

    fn show_greeter(&self) {
        self.set_launcher(false);
        self.bar.popdown();
        self.greeter.reset();
        self.greeter_layer.set_can_target(true);
        self.greeter_layer.set_reveal_child(true);
    }
}

impl Host for PreviewHost {
    fn perform(&self, action: &Action) {
        match action {
            Action::Launcher => self.set_launcher(!self.launcher_layer.reveals_child()),
            Action::ControlCenter => {
                self.set_launcher(false);
                self.bar.toggle_control();
            }
            Action::Notifications => {
                self.set_launcher(false);
                self.bar.toggle_history();
            }
            Action::Shortcuts => {
                self.set_launcher(false);
                self.bar.toggle_shortcuts();
            }
            Action::SwitchWindow => {
                self.set_launcher(false);
                self.bar.toggle_switcher();
            }
            Action::Terminal => self.open(AppKind::Console),
            Action::Settings => self.open(AppKind::Settings),
            Action::Files => self.open(AppKind::Files),
            Action::Monitor => self.open(AppKind::Monitor),
            Action::Workspace(n) => self.wm.switch(n.saturating_sub(1) as usize),
            Action::MoveToWorkspace(n) => self.wm.move_focused(n.saturating_sub(1) as usize),
            Action::Focus(d) => self.wm.focus_dir(*d),
            Action::Swap(d) => self.wm.swap_dir(*d),
            Action::Close => self.wm.close_focused(),
            Action::ToggleMonocle => self.wm.toggle_monocle(),
            Action::NextPhase => {
                let next = self.ctx.theme.appearance().state.dominant().next();
                self.ctx.config.update(|c| c.appearance.mode = AppearanceMode::Fixed(next));
            }
            Action::Logout => self.show_greeter(),
            Action::Exec(cmd) => standalone::spawn_shell(cmd),
            Action::VolumeUp
            | Action::VolumeDown
            | Action::ToggleMute
            | Action::BrightnessUp
            | Action::BrightnessDown => {
                let (platform, action) = (self.ctx.platform.clone(), action.clone());
                let (ctx, osd) = (self.ctx.clone(), self.osd.clone());
                glib::spawn_future_local(async move {
                    let shown = gtk::gio::spawn_blocking(move || adjust(&platform, &action)).await.ok().flatten();
                    ctx.feed.refresh_status();
                    if let Some(shown) = shown {
                        osd.show(&shown);
                    }
                });
            }
            Action::Lock
            | Action::MediaPlayPause
            | Action::MediaNext
            | Action::MediaPrevious
            | Action::Screenshot(_) => {
                self.ctx.notify("Preview", &action.label(), "Only available in a real session", None);
            }
        }
    }

    fn dismiss_overlays(&self) {
        self.set_launcher(false);
        self.bar.popdown();
    }
}

fn adjust(platform: &Platform, action: &Action) -> Option<Osd> {
    const STEP: f32 = 0.05;
    match action {
        Action::VolumeUp | Action::VolumeDown | Action::ToggleMute => {
            let state = platform.audio.state();
            let (volume, muted) = match action {
                Action::VolumeUp => ((state.volume + STEP).clamp(0.0, 1.0), false),
                Action::VolumeDown => ((state.volume - STEP).clamp(0.0, 1.0), state.muted),
                _ => (state.volume, !state.muted),
            };
            platform.audio.set_volume(volume).ok()?;
            platform.audio.set_muted(muted).ok()?;
            Some(Osd { kind: OsdKind::Volume, level: volume, muted })
        }
        _ => {
            let current = platform.display.brightness()?;
            let level = match action {
                Action::BrightnessUp => current + STEP,
                _ => current - STEP,
            }
            .clamp(0.0, 1.0);
            platform.display.set_brightness(level).ok()?;
            Some(Osd { kind: OsdKind::Brightness, level, muted: false })
        }
    }
}

fn open_app(ctx: &Ctx, wm: &Wm, kind: AppKind) {
    if kind.single_instance()
        && let Some(id) = wm.find(kind)
    {
        wm.focus(id);
        return;
    }
    let title = |s: &str| Rc::new(RefCell::new(s.to_string()));
    let (widget, t) = match kind {
        AppKind::Files => (mojave_files::build(ctx), title("Files")),
        AppKind::Monitor => (mojave_monitor::build(ctx), title("Monitor")),
        AppKind::Settings => (mojave_settings::build(ctx), title("Settings")),
        AppKind::Console => {
            let wm2 = wm.clone();
            let c = console::build(move || wm2.title_changed());
            (c.widget, c.title)
        }
    };
    wm.open(kind, widget, t);
}

fn shortcuts(ctx: &Ctx, bindings: &[Keybinding]) -> [gtk::ShortcutController; 2] {
    let [bubble, capture] = [gtk::PropagationPhase::Bubble, gtk::PropagationPhase::Capture].map(|phase| {
        let ctrl = gtk::ShortcutController::new();
        ctrl.set_propagation_phase(phase);
        ctrl
    });
    for kb in bindings {
        let Some((accel, trigger)) =
            keys::accel_for(&kb.chord, true).and_then(|a| gtk::ShortcutTrigger::parse_string(&a).map(|t| (a, t)))
        else {
            eprintln!("mojave-shell: keybinding `{}` has no preview equivalent", kb.chord);
            continue;
        };
        let c = ctx.clone();
        let action = kb.action.clone();
        let cb = gtk::CallbackAction::new(move |_, _| {
            c.perform(action.clone());
            glib::Propagation::Stop
        });
        let ctrl = if accel.ends_with("Tab") { &capture } else { &bubble };
        ctrl.add_shortcut(gtk::Shortcut::new(Some(trigger), Some(cb)));
    }
    [bubble, capture]
}

fn build(app: &gtk::Application, opts: &Options) {
    let native = Platform::native();

    let platform = if opts.live { native } else { Platform { apps: native.apps.clone(), ..Platform::mock() } };
    let ctx = standalone::context(platform, true);
    if let Some(m) = opts.at {
        ctx.clock.set_minute(m);
    }
    if let Some(s) = opts.speed {
        ctx.clock.set_scale(s);
    }

    let (width, height) = gtk::gdk::Display::default()
        .and_then(|d| d.monitors().item(0).and_downcast::<gtk::gdk::Monitor>())
        .map_or((1440, 900), |m| (m.geometry().width().min(1440), m.geometry().height().min(900)));
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("Mojave Adaptive — Preview")
        .default_width(width)
        .default_height(height)
        .css_classes(["mojave"])
        .build();

    let overlay = gtk::Overlay::new();
    let wallpaper = WallpaperView::new(&ctx.theme, ViewSource::from_config(&ctx.config.get().wallpaper));
    overlay.set_child(Some(&wallpaper.widget));
    let shown = RefCell::new(ctx.config.get().wallpaper.clone());
    ctx.config.connect_changed(move |cfg| {
        if *shown.borrow() != cfg.wallpaper {
            *shown.borrow_mut() = cfg.wallpaper.clone();
            wallpaper.set_source(ViewSource::from_config(&cfg.wallpaper));
        }
    });

    let control = mojave_control::build(&ctx);
    let history = mojave_notify::history(&ctx);
    let wm = Wm::new(&ctx);
    let w = wm.clone();
    let bar = Bar::new(&ctx, &control, &history, Rc::new(move |id| w.focus(id)));
    let column = vbox(0);
    column.append(&bar.widget);
    column.append(wm.widget());
    overlay.add_overlay(&column);

    let launcher = mojave_launcher::build(&ctx);
    launcher.widget.set_halign(gtk::Align::Center);
    launcher.widget.set_valign(gtk::Align::Start);
    launcher.widget.set_margin_top(140);
    launcher.widget.set_width_request(560);
    let scrim = gtk::Box::new(gtk::Orientation::Vertical, 0);
    scrim.add_css_class("mj-scrim");
    scrim.set_hexpand(true);
    scrim.set_vexpand(true);
    let layer = gtk::Overlay::new();
    layer.set_child(Some(&scrim));
    layer.add_overlay(&launcher.widget);
    let launcher_layer = gtk::Revealer::builder()
        .transition_type(gtk::RevealerTransitionType::Crossfade)
        .transition_duration(120)
        .child(&layer)
        .can_target(false)
        .build();
    overlay.add_overlay(&launcher_layer);

    let popups = mojave_notify::popups(&ctx);
    popups.set_halign(gtk::Align::End);
    popups.set_valign(gtk::Align::Start);
    let place_popups = {
        let (c, p) = (ctx.clone(), popups.downgrade());
        move || {
            let Some(p) = p.upgrade() else { return };
            let inset = c.theme.style().metrics().bar_inset as i32;
            p.set_margin_top(c.config.get().bar.height as i32 + inset + 8);
            p.set_margin_end(8 + inset);
        }
    };
    place_popups();
    let pp = place_popups.clone();
    ctx.config.connect_changed(move |_| pp());
    ctx.theme.connect_style(move |_| place_popups());
    overlay.add_overlay(&popups);

    let user = std::env::var("USER").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| "user".into());
    let looks = Rc::new(mojave_greet::appearance::Looks::new(
        mojave_greet::appearance::Store::system_only(ctx.config.get().appearance.style),
        ctx.clone(),
        None,
    ));
    let greeter = mojave_greet::build(
        &ctx,
        looks,
        GreeterOptions {
            backend: Rc::new(MockBackend::new(vec![user.clone()], "mojave")),
            users: vec![User { name: user, full_name: None, uid: 0 }],
            sessions: vec![SessionEntry {
                id: "mojave".into(),
                name: "Mojave".into(),
                comment: None,
                exec: "mojave-session".into(),
            }],
            state_path: None,
            hint: Some("Preview: password is “mojave”.".into()),
            notice: None,
            initial_user: 0,
        },
    );
    let greeter_layer = gtk::Revealer::builder()
        .transition_type(gtk::RevealerTransitionType::Crossfade)
        .transition_duration(220)
        .child(&greeter.widget)
        .reveal_child(opts.greeter)
        .can_target(opts.greeter)
        .build();
    overlay.add_overlay(&greeter_layer);
    window.set_child(Some(&overlay));

    let host = Rc::new(PreviewHost {
        ctx: ctx.clone(),
        wm: wm.clone(),
        bar: bar.clone(),
        launcher,
        launcher_layer: launcher_layer.clone(),
        greeter,
        greeter_layer: greeter_layer.clone(),
        osd: mojave_notify::indicator(&ctx, &bar.widget),
    });
    ctx.set_host(host.clone());
    let layer = greeter_layer.clone();
    host.greeter.connect_done(move || {
        layer.set_reveal_child(false);
        layer.set_can_target(false);
    });

    let h = host.clone();
    host.launcher.connect_done(move || h.set_launcher(false));
    let click = gtk::GestureClick::new();
    let h = host.clone();
    click.connect_released(move |_, _, _, _| h.set_launcher(false));
    scrim.add_controller(click);

    let b = bar.clone();
    let w = wm.clone();
    let sync = move || {
        b.set_workspaces(&w.workspaces());
        b.set_windows(w.windows());
    };
    sync();
    wm.connect_changed(sync);

    let current = Rc::new(RefCell::new(shortcuts(&ctx, &ctx.config.get().keybindings.0)));
    for ctrl in current.borrow().iter() {
        window.add_controller(ctrl.clone());
    }
    let (c, win) = (ctx.clone(), window.downgrade());
    let last = RefCell::new(ctx.config.get().keybindings.clone());
    ctx.config.connect_changed(move |cfg| {
        if *last.borrow() == cfg.keybindings {
            return;
        }
        *last.borrow_mut() = cfg.keybindings.clone();
        if let Some(win) = win.upgrade() {
            for ctrl in current.borrow().iter() {
                win.remove_controller(ctrl);
            }
            let next = shortcuts(&c, &cfg.keybindings.0);
            for ctrl in &next {
                win.add_controller(ctrl.clone());
            }
            *current.borrow_mut() = next;
        }
    });

    for kind in [AppKind::Monitor, AppKind::Files, AppKind::Console] {
        open_app(&ctx, &wm, kind);
    }
    wm.switch(1);
    open_app(&ctx, &wm, AppKind::Settings);
    wm.switch(0);

    daemon::bridge(&ctx, true);
    watch_battery(&ctx);

    let c = ctx.clone();
    let live = opts.live;
    glib::timeout_add_local_once(Duration::from_millis(1200), move || {
        let hw = if live { "Live data from this machine." } else { "Simulated FreeBSD hardware." };
        c.notifier.notify(NewNotification {
            app: "Mojave".into(),
            summary: "Preview session".into(),
            body: format!(
                "{hw} Super is Ctrl here: {} launcher, {} console, {}…{} workspaces, {} next phase.",
                keys::preview_label("super + d"),
                keys::preview_label("super + Return"),
                keys::preview_label("super + 1"),
                keys::preview_label("super + 0"),
                keys::preview_label("super + shift + p"),
            ),
            icon: Some("mojave".into()),
            ..Default::default()
        });
    });

    window.present();
    open_surfaces(&host, &opts.open);

    if let Some(path) = opts.screenshot.clone() {
        let (win, b, app, osd) = (window.clone(), bar.clone(), app.clone(), host.osd.clone());
        let attempts = Cell::new(0);
        glib::timeout_add_local_once(Duration::from_millis(opts.delay_ms), move || {
            glib::timeout_add_local(Duration::from_millis(250), move || {
                let mut popovers = b.popovers();
                popovers.push(osd.popover().clone());
                match capture::save_png(win.upcast_ref(), &popovers, &path) {
                    Ok(()) => println!("mojave-shell: wrote {path}"),
                    Err(_) if attempts.replace(attempts.get() + 1) < 20 => return glib::ControlFlow::Continue,
                    Err(e) => eprintln!("mojave-shell: screenshot failed: {e}"),
                }
                app.quit();
                glib::ControlFlow::Break
            });
        });
    }
}

fn open_surfaces(host: &Rc<PreviewHost>, surfaces: &[Surface]) {
    if surfaces.is_empty() {
        return;
    }
    let (host, surfaces) = (host.clone(), surfaces.to_vec());
    glib::timeout_add_local_once(Duration::from_millis(600), move || {
        for s in surfaces {
            match s {
                Surface::App(kind) => host.open(kind),
                Surface::Launcher => host.set_launcher(true),
                Surface::Control => host.perform(&Action::ControlCenter),
                Surface::Notifications => host.perform(&Action::Notifications),
                Surface::Shortcuts => host.perform(&Action::Shortcuts),
                Surface::Switcher => host.perform(&Action::SwitchWindow),
                Surface::Notification => {
                    host.ctx.notifier.notify(NewNotification {
                        app: "Power".into(),
                        summary: "Battery low".into(),
                        body: "15% remaining, about 42 min left".into(),
                        icon: Some("battery-low".into()),
                        actions: vec![("suspend".into(), "Suspend now".into()), ("dismiss".into(), "Dismiss".into())],
                        ..Default::default()
                    });
                }
                Surface::Osd => host.osd.show(&Osd { kind: OsdKind::Volume, level: 0.64, muted: false }),
            }
        }
    });
}

fn watch_battery(ctx: &Ctx) {
    let warned = Cell::new(false);
    let c = ctx.clone();
    ctx.feed.connect_status(move |st| {
        let Some(b) = &st.battery else { return };
        let low = c.config.get().power.low_battery_percent as f32;
        if b.state != BatteryState::Discharging {
            warned.set(false);
        } else if b.percent <= low && !warned.replace(true) {
            let left = b.minutes_remaining.map(|m| format!(", about {} left", format::minutes(m))).unwrap_or_default();
            c.notifier.notify(NewNotification {
                app: "Power".into(),
                summary: "Battery low".into(),
                body: format!("{:.0}% remaining{left}. Connect power.", b.percent),
                urgency: Urgency::Critical,
                icon: Some("battery-low".into()),
                ..Default::default()
            });
        }
    });
}
