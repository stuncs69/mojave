use std::cell::RefCell;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, gio};
use mojave_core::UiStyle;
use mojave_core::greet::SOCKET_ENV;
use mojave_greet::backend::{GreetdBackend, MockBackend};
use mojave_greet::users::{self, User};
use mojave_greet::{APP_ID, GreeterOptions, state};
use mojave_platform::Platform;
use mojave_platform::desktop_entry::{SessionEntry, scan_sessions, session_dirs};
use mojave_ui::standalone;
use mojave_ui::wallpaper::WallpaperView;
use mojave_ui::x11;

const NOTICE_ENV: &str = "MOJAVE_GREET_NOTICE";
const STYLE_ENV: &str = "MOJAVE_GREET_STYLE";

fn login_style() -> Option<UiStyle> {
    let name = std::env::var(STYLE_ENV).ok().filter(|s| !s.is_empty())?;
    Some(UiStyle::ALL.into_iter().find(|s| s.id() == name).unwrap_or_else(|| {
        eprintln!("mojave-greet: unknown {STYLE_ENV} `{name}`; using modern");
        UiStyle::Modern
    }))
}

fn cover(app: &gtk::Application, ctx: &mojave_ui::Ctx, main: &gtk::Window, covers: &RefCell<Vec<gtk::Window>>) {
    let Some(display) = gdk::Display::default() else { return };
    let Some(primary) = x11::primary_monitor(&display) else {
        main.fullscreen();
        return;
    };
    if main.is_realized() {
        x11::reposition(main, &primary);
    } else if !x11::unmanage(main, &primary) {
        main.set_default_size(primary.geometry().width(), primary.geometry().height());
        main.fullscreen_on_monitor(&primary);
    }
    for window in covers.take() {
        window.destroy();
    }
    let mut next = Vec::new();
    for monitor in display.monitors().iter::<gdk::Monitor>().flatten().filter(|m| m != &primary) {
        let window: gtk::Window = gtk::ApplicationWindow::builder()
            .application(app)
            .decorated(false)
            .css_classes(["mojave"])
            .child(&WallpaperView::new(&ctx.theme).widget)
            .build()
            .upcast();
        let main = main.downgrade();
        window.connect_is_active_notify(move |w| {
            if w.is_active()
                && let Some(main) = main.upgrade()
            {
                main.present();
            }
        });
        if !x11::unmanage(&window, &monitor) {
            window.fullscreen_on_monitor(&monitor);
        }
        window.set_visible(true);
        next.push(window);
    }
    *covers.borrow_mut() = next;
}

const USAGE: &str = "usage: mojave-greet [--demo] [--windowed]

  --demo        mock login for trying the greeter (password: mojave); implies --windowed
  --windowed    open a normal window instead of covering the screen
  --help        show this help

Without --demo, the greeter connects to the login daemon socket named by GREETD_SOCK.
MOJAVE_GREET_STYLE (modern, classic, soft or console; mojave-login sets it from login.toml)
picks the interface style.";

fn options(demo: bool) -> Result<GreeterOptions, (String, u8)> {
    let sessions = scan_sessions(&session_dirs());
    if demo {
        let user = std::env::var("USER").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| "user".into());
        let sessions = if sessions.is_empty() {
            vec![SessionEntry {
                id: "mojave".into(),
                name: "Mojave".into(),
                comment: None,
                exec: "mojave-session".into(),
            }]
        } else {
            sessions
        };
        return Ok(GreeterOptions {
            backend: Rc::new(MockBackend::new(vec![user.clone()], "mojave")),
            users: vec![User { name: user, full_name: None }],
            sessions,
            state_path: None,
            hint: Some("Demo: password is “mojave”.".into()),
            notice: None,
        });
    }
    let Some(path) = std::env::var_os(SOCKET_ENV).filter(|p| !p.is_empty()).map(PathBuf::from) else {
        return Err((format!("{SOCKET_ENV} is not set; run under mojave-login or use --demo"), 2));
    };
    let backend = GreetdBackend::connect(&path).map_err(|e| (format!("{}: {e}", path.display()), 1))?;
    Ok(GreeterOptions {
        backend: Rc::new(backend),
        users: users::local_users(),
        sessions,
        state_path: Some(state::default_path()),
        hint: None,
        notice: std::env::var(NOTICE_ENV).ok().filter(|n| !n.is_empty()),
    })
}

fn main() -> ExitCode {
    mojave_ui::window::init("mojave-greet");
    let (mut demo, mut windowed) = (false, false);
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--demo" => demo = true,
            "--windowed" => windowed = true,
            "--help" | "-h" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("mojave-greet: unknown argument `{other}`\n\n{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    windowed |= demo;

    let opts = match options(demo) {
        Ok(o) => RefCell::new(Some(o)),
        Err((msg, code)) => {
            eprintln!("mojave-greet: {msg}");
            return ExitCode::from(code);
        }
    };

    let app = gtk::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::NON_UNIQUE).build();
    let greeter = RefCell::new(None);
    app.connect_activate(move |app| {
        let Some(opts) = opts.borrow_mut().take() else { return };
        let ctx = standalone::context(Platform::native(), false);
        if let Some(style) = login_style() {
            ctx.theme.set_style(style);
        }
        let g = mojave_greet::build(&ctx, opts);
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title("Mojave login")
            .css_classes(["mojave"])
            .child(&g.widget)
            .build();
        if windowed {
            window.set_default_size(1280, 800);
        } else {
            window.set_decorated(false);
            let covers = Rc::new(RefCell::new(Vec::new()));
            let main: gtk::Window = window.clone().upcast();
            cover(app, &ctx, &main, &covers);
            if let Some(display) = gdk::Display::default() {
                let (app, ctx) = (app.clone(), ctx.clone());
                x11::on_monitors_changed(&display, move || cover(&app, &ctx, &main, &covers));
            }
        }
        let a = app.clone();
        g.connect_done(move || a.quit());
        *greeter.borrow_mut() = Some(g);
        window.present();
    });
    if app.run_with_args::<&str>(&[]) == gtk::glib::ExitCode::SUCCESS { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
