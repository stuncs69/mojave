use std::cell::RefCell;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use mojave_core::UiStyle;
use mojave_core::greet::SOCKET_ENV;
use mojave_core::profile::LoginProfile;
use mojave_greet::appearance::{self, Looks, Store, choose_initial, profile_dir};
use mojave_greet::backend::{GreetdBackend, MockBackend};
use mojave_greet::state::GreeterState;
use mojave_greet::users::{self, User};
use mojave_greet::{APP_ID, GreeterOptions, state};
use mojave_platform::Platform;
use mojave_platform::desktop_entry::{SessionEntry, scan_sessions, session_dirs};
use mojave_ui::x11;

const NOTICE_ENV: &str = "MOJAVE_GREET_NOTICE";
const STYLE_ENV: &str = "MOJAVE_GREET_STYLE";

fn parse_style(name: &str, origin: &str) -> UiStyle {
    UiStyle::ALL.into_iter().find(|s| s.id() == name).unwrap_or_else(|| {
        eprintln!("mojave-greet: unknown style `{name}` from {origin}; using modern");
        UiStyle::Modern
    })
}

fn env_style() -> Option<UiStyle> {
    let name = std::env::var(STYLE_ENV).ok().filter(|s| !s.is_empty())?;
    Some(parse_style(&name, STYLE_ENV))
}

fn cover(app: &gtk::Application, looks: &Looks, main: &gtk::Window, covers: &RefCell<Vec<gtk::Window>>) {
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
    looks.wallpapers().drop_covers();
    let mut next = Vec::new();
    for monitor in display.monitors().iter::<gdk::Monitor>().flatten().filter(|m| m != &primary) {
        let window: gtk::Window = gtk::ApplicationWindow::builder()
            .application(app)
            .decorated(false)
            .css_classes(["mojave"])
            .child(&looks.wallpapers().cover().widget)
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

const USAGE: &str = "usage: mojave-greet [--demo] [--windowed] [--style STYLE]

  --demo         mock login for trying the greeter (password: mojave); implies --windowed
  --windowed     open a normal window instead of covering the screen
  --style STYLE  modern, classic, soft or console: the look used until a user's own look is known
  --help         show this help

Without --demo, the greeter connects to the login daemon socket named by GREETD_SOCK.
Each user's published appearance is read from the directory named by MOJAVE_GREET_PROFILES;
MOJAVE_GREET_STYLE (set by mojave-login from login.toml) is the look before any user is known.";

fn options(demo: bool) -> Result<GreeterOptions, (String, u8)> {
    let sessions = scan_sessions(&session_dirs());
    if demo {
        let user = users::current().unwrap_or_else(|| User {
            name: std::env::var("USER").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| "user".into()),
            full_name: None,
            uid: 1000,
        });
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
            backend: Rc::new(MockBackend::new(vec![user.name.clone()], "mojave")),
            users: vec![user],
            sessions,
            state_path: None,
            hint: Some("Demo: password is “mojave”.".into()),
            notice: None,
            initial_user: 0,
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
        initial_user: 0,
    })
}

fn settle() {
    let context = glib::MainContext::default();
    for _ in 0..64 {
        if !context.iteration(false) {
            break;
        }
    }
}

fn main() -> ExitCode {
    mojave_ui::window::init("mojave-greet");
    let (mut demo, mut windowed) = (false, false);
    let mut style = env_style();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--demo" => demo = true,
            "--windowed" => windowed = true,
            "--style" => match args.next() {
                Some(name) => style = Some(parse_style(&name, "--style")),
                None => {
                    eprintln!("mojave-greet: --style needs a name\n\n{USAGE}");
                    return ExitCode::from(2);
                }
            },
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
    let system = LoginProfile::system(style.unwrap_or(UiStyle::Modern));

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
        let Some(mut opts) = opts.borrow_mut().take() else { return };
        let platform = Platform::native();
        let remembered = opts.state_path.as_deref().map(GreeterState::load).unwrap_or_default();
        let store = Store::load(profile_dir(), &opts.users, system.clone());
        let initial = choose_initial(&opts.users, &store.has_profiles(), remembered.last_user.as_deref());
        opts.initial_user = initial.selected;
        if !windowed {
            appearance::restore_displays(&platform, store.profile(initial.look));
            settle();
        }
        let ctx = appearance::context(platform, store.profile(initial.look));
        let looks = Rc::new(Looks::new(store, ctx.clone(), initial.look));
        let g = mojave_greet::build(&ctx, looks.clone(), opts);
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
            cover(app, &looks, &main, &covers);
            if let Some(display) = gdk::Display::default() {
                let (app, looks) = (app.clone(), looks.clone());
                x11::on_monitors_changed(&display, move || cover(&app, &looks, &main, &covers));
            }
        }
        let a = app.clone();
        g.connect_done(move || a.quit());
        *greeter.borrow_mut() = Some(g);
        window.present();
    });
    if app.run_with_args::<&str>(&[]) == gtk::glib::ExitCode::SUCCESS { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
